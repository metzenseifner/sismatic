//! One relay task per device, draining that device's outbox queue in order.
//!
//! # Task shape
//!
//! One task per *device*, where `sismatic-sync` runs one per `(device, field)`.
//! The two grains answer different questions. Sync splits by field so a wedged
//! poll of one field cannot stall another. The relay must not split, because
//! per-device FIFO order is a correctness requirement: a `SetMetadata` and the
//! `StartRecording` that follows it have to reach the device in the order they
//! were submitted, and two tasks on one device would race for the device's
//! exchange lock in whatever order the scheduler chose.
//!
//! # Error discipline
//!
//! Unlike a poll loop, a relay loop reports every failure at `warn!`. The sync
//! driver suppresses repeats because its log volume scales with the tick rate,
//! a number chosen for data freshness. A relay's volume scales with how many
//! writes an operator submitted, so every failure is a distinct event with a
//! distinct write id and is worth a line.

use std::sync::Arc;
use std::time::Duration;

use std::collections::{BTreeMap, HashMap};

use chrono::{SecondsFormat, Utc};
use sismatic_api_types::{BatchId, Intent, ReadValue, Timestamp, WriteId, WriteRecord};
use sismatic_core::device_span;
use sismatic_core::devices::config::Uuid;
use sismatic_core::devices::device::Device;
use sismatic_core::devices::group::DeviceGroup;
use sismatic_core::devices::registry::Registry;
use sismatic_core::protocol::instructions::query::Query;
use sismatic_core::protocol::{RecordingState, Value};
use sismatic_store::outbox::{Claim, DynReconcile, DynWriteDrain, Outcome, Reconcile, WriteDrain};
use sismatic_translate::intent as translate;
use sismatic_translate::value as dto;
use tokio::sync::watch;
use tokio::task::{self, JoinSet};
use tokio::time::MissedTickBehavior;
use tokio_util::sync::CancellationToken;
use tracing::{Instrument, Level, info, instrument, warn};

/// How often an idle relay task looks for work.
///
/// A plain interval rather than a notification, because the port is a trait and
/// a database adapter cannot promise one. A `tokio::sync::Notify` fast path can
/// be added later without changing the port.
#[derive(Debug, Clone)]
pub struct RelayConfig {
    /// The delay, and where a new one arrives when the deployment changes it.
    ///
    /// A channel for the same reason `sismatic_sync::SyncConfig::fields` is one:
    /// this is a number an operator moves while the process runs — it trades
    /// idle wake-ups against how long an accepted write waits — and the
    /// alternative to a channel is a restart that drops the fleet's SSH
    /// sessions to change it. A deployment that never does passes [`fixed`].
    pub poll: watch::Receiver<Duration>,
}

/// A drain rate that will never change: the one value, and no sender behind it.
///
/// The relay's counterpart of `sismatic_sync::fixed`, and the same reading of a
/// closed channel — a loop that finds the sender gone stops listening and keeps
/// the rate it has.
#[must_use]
pub fn fixed(poll: Duration) -> watch::Receiver<Duration> {
    watch::channel(poll).1
}

/// One device's relay task, and the configuration it was started for.
struct Running {
    /// The [`uuid`] of the config this task captured. A device is immutable, so
    /// an edited one is *replaced*, and the task is left holding an
    /// `Arc<Device>` the registry no longer hands out — which for a relay means
    /// dispatching writes down a connection nobody else can see. The id cannot
    /// tell that; this can.
    ///
    /// [`uuid`]: sismatic_core::devices::config::DeviceConfig::uuid
    device: Uuid,
    cancel: CancellationToken,
}

/// What one pass of [`RelayHandle::apply`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RelayChange {
    pub started: usize,
    pub stopped: usize,
    /// Replaced devices, whose task was stopped and started against the new
    /// handle.
    pub rebound: usize,
    pub unchanged: usize,
}

pub struct RelayHandle {
    tasks: JoinSet<()>,
    cancel: CancellationToken,
    /// One entry per device with a task running, keyed by device id.
    running: BTreeMap<String, Running>,
    /// Which device each task serves, by tokio task id. A task that panicked
    /// hands back only a `JoinError`, which names the task and not the device;
    /// this is how its warning names the device anyway. Kept apart from
    /// [`running`](Self::running) because a stopped task leaves that map at
    /// once but may finish — or fail — after it.
    task_devices: HashMap<task::Id, String>,
    /// Everything needed to start another task. Held rather than passed to
    /// [`apply`](Self::apply), because a fleet change says only *which* devices
    /// exist — the drain and the rate are properties of the deployment and have
    /// not moved.
    registry: Arc<Registry>,
    drain: DynWriteDrain,
    reconcile: DynReconcile,
    poll: watch::Receiver<Duration>,
}

impl RelayHandle {
    /// Signal every task to stop and wait for in-flight exchanges to finish.
    /// Cooperative, as `SyncHandle::shutdown` is: a claimed write
    /// completes its SIS exchange rather than being abandoned half-settled.
    #[instrument(name = "intent_relay_shutdown", skip(self), fields(tasks = self.tasks.len()))]
    pub async fn shutdown(mut self) {
        self.cancel.cancel();
        while self.tasks.join_next().await.is_some() {}
        info!("intent relay stopped");
    }

    /// Make the running tasks match the registry's current device set.
    ///
    /// The diff is by [`uuid`], so a reload that left a device alone leaves its
    /// relay task — and the per-device FIFO ordering that task is the sole
    /// owner of — completely undisturbed.
    ///
    /// Stopping is cooperative and does **not** wait, which is what makes this
    /// safe to call from a reconciler holding other handles: a task mid-dispatch
    /// finishes its SIS exchange and settles the write it claimed, rather than
    /// being abandoned with a row stuck `InFlight`. The consequence worth
    /// knowing is that a removed device's task may still be draining for one
    /// exchange after this returns, so cancelling that device's *queued* writes
    /// has to happen after the task is told to stop, not before.
    ///
    /// [`uuid`]: sismatic_core::devices::config::DeviceConfig::uuid
    pub fn apply(&mut self) -> RelayChange {
        while let Some(joined) = self.tasks.try_join_next_with_id() {
            let task = match &joined {
                Ok((task, ())) => *task,
                Err(err) => err.id(),
            };
            let device = self.task_devices.remove(&task);
            if let Err(err) = joined {
                let device = device.as_deref().unwrap_or("unknown");
                warn!(device, %err, "intent relay for device {device} ended abnormally");
            }
        }

        let wanted: BTreeMap<String, Arc<Device>> = self
            .registry
            .devices()
            .into_iter()
            .map(|device| (device.id().to_owned(), device))
            .collect();

        let mut change = RelayChange::default();

        // Principle: diff by identity, not by id: a task is stale when its device id left or its
        // `uuid` changed, so a reload that kept a device keeps its task and its FIFO order.
        let stale: Vec<String> = self
            .running
            .iter()
            .filter(|(id, running)| {
                wanted
                    .get(*id)
                    .is_none_or(|device| device.config().uuid != running.device)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in stale {
            if let Some(running) = self.running.remove(&id) {
                running.cancel.cancel();
            }
            if wanted.contains_key(&id) {
                change.rebound += 1;
            } else {
                change.stopped += 1;
            }
        }

        let mut spawned = 0usize;
        for (id, device) in wanted {
            if self.running.contains_key(&id) {
                change.unchanged += 1;
                continue;
            }
            let uuid = device.config().uuid;
            let cancel = self.cancel.child_token();
            // The span is opened here rather than by `#[instrument]` so it is
            // the shared device span: every non-credential config field, under
            // the names every per-device task uses. See `devices::log_fields`.
            let span = device_span!(Level::INFO, "intent_relay", device.config());
            let task = self.tasks.spawn(
                relay_loop(
                    device,
                    Arc::clone(&self.registry),
                    self.drain.clone(),
                    self.reconcile.clone(),
                    self.poll.clone(),
                    cancel.clone(),
                )
                .instrument(span),
            );
            self.task_devices.insert(task.id(), id.clone());
            self.running.insert(
                id,
                Running {
                    device: uuid,
                    cancel,
                },
            );
            spawned += 1;
        }
        // A replaced device was stopped above and spawned just now; charge it
        // once, to the more specific of the two.
        change.started = spawned - change.rebound;
        change
    }
}

pub fn spawn(
    registry: Arc<Registry>,
    drain: DynWriteDrain,
    reconcile: DynReconcile,
    cfg: RelayConfig,
) -> RelayHandle {
    // Think: build the handle empty and let `apply` start the tasks, so startup and a reload
    // go through the same diff.
    let mut handle = RelayHandle {
        tasks: JoinSet::new(),
        cancel: CancellationToken::new(),
        running: BTreeMap::new(),
        task_devices: HashMap::new(),
        registry,
        drain,
        reconcile,
        poll: cfg.poll,
    };
    handle.apply();
    info!(tasks = handle.tasks.len(), "intent relay started");
    handle
}

/// Drain one device's queue on a schedule that may be re-set under it.
///
/// The ticker is rebuilt rather than adjusted, because a `tokio` interval's
/// period is fixed at construction — and the outer loop is what makes that
/// legible: one pass of it is one drain rate, and a new rate is a new pass. The
/// rebuild costs one immediate tick, which is a drain against a queue that is
/// usually empty.
///
/// Unlike the sync driver's, this loop watches its own channel rather than being
/// restarted by a supervisor, and the two differ because the *shape* of the two
/// changes does. A drain rate is a number every task reads again, so a channel
/// reaches them all with nothing to start or stop. A device appearing or leaving
/// changes which tasks should exist at all, which needs somewhere holding the
/// `JoinSet` — [`RelayHandle::apply`] for this crate, the supervisor task for
/// sync.
///
/// The split is also why this loop is not restarted by a re-paced rate: a
/// re-pace is a value it can pick up itself, where a replaced device means this
/// task is holding the wrong `Arc<Device>` and only something outside it can fix
/// that.
async fn relay_loop(
    device: Arc<Device>,
    registry: Arc<Registry>,
    drain: DynWriteDrain,
    reconcile: DynReconcile,
    mut poll: watch::Receiver<Duration>,
    cancel: CancellationToken,
) {
    // Principle: recover before draining: `recover` settles what a previous process left
    // `InFlight` before the first `claim_next`, so a stranded write is never overtaken.
    // The span's own `[INTENT_RELAY - START]` line names the device only
    // because the server's log writer appends it (`sismatic_server::telemetry`);
    // this line says so on its own, for any other subscriber.
    info!("intent relay for device {} started", device.id());
    recover(&device, drain.as_ref(), reconcile.as_ref()).await;

    // Whether anyone can still publish a rate. A closed channel is a deployment
    // whose rate was decided once, not a failure — see `fixed`.
    let mut watching = true;

    'repace: loop {
        let mut ticker = tokio::time::interval(*poll.borrow_and_update());
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);

        loop {
            tokio::select! {
                _ = cancel.cancelled() => break 'repace,
                changed = poll.changed(), if watching => match changed {
                    // Back to the top, where the ticker is built from whatever
                    // was published. Re-pacing on a value that did not actually
                    // move costs one drain of an empty queue, which is cheaper
                    // than comparing and far cheaper than getting it wrong.
                    Ok(()) => {
                        info!(poll_ms = poll.borrow().as_millis(), "re-pacing the relay");
                        continue 'repace;
                    }
                    Err(_) => watching = false,
                },
                _ = ticker.tick() => {
                    // Drain the whole queue rather than one per tick, so a burst of
                    // six metadata writes plus a start does not take seven ticks.
                    while !cancel.is_cancelled()
                        && dispatch_one(&device, &registry, drain.as_ref(), reconcile.as_ref()).await {}
                }
            }
        }
    }
    info!("intent relay for device {} stopped", device.id());
}

/// Claim whatever is next for this device, run it, settle it. Returns whether
/// there was work, so the caller knows whether to look again immediately.
async fn dispatch_one(
    device: &Device,
    registry: &Registry,
    drain: &dyn WriteDrain,
    reconcile: &dyn Reconcile,
) -> bool {
    // Principle: single consumer per batch (Aggregator, Hohpe and Woolf): only the task whose
    // `claim_next` returns `Claim::Batch` runs the batch; the others found nothing to claim.
    let Ok(Some(claim)) = drain.claim_next(device.id().to_string(), now()).await else {
        return false;
    };

    match claim {
        Claim::One(record) => dispatch_alone(device, drain, reconcile, record).await,
        // This task completed the barrier, so it owns the whole batch. Every
        // other member's loop found its row already claimed and moved on.
        Claim::Batch { id, records } => dispatch_batch(registry, drain, &id, records).await,
    }
    true
}

/// One write against one device.
async fn dispatch_alone(
    device: &Device,
    drain: &dyn WriteDrain,
    reconcile: &dyn Reconcile,
    record: WriteRecord,
) {
    // Principle: check the precondition at the device, not only at admission: a metadata write
    // or reboot re-reads `RUNNING_STATE` first, because the front panel may have started a take.
    // The two places a stale desired recording state can still do damage: a
    // recording started from the front panel between admission and now. Re-read
    // the device before a metadata write or a reboot, and only before those —
    // every other intent is admissible in every desired state or is itself a
    // change to one. For a reboot the stake is higher than a sealed register:
    // the take itself would end.
    if matches!(record.intent, Intent::SetMetadata { .. } | Intent::Reboot)
        && let Some(state) = observe_state(device, reconcile).await
        && state.is_recording()
    {
        let reason = "a recording was in progress when this write reached the device";
        let _ = drain
            .settle(record.id, Outcome::Failed(reason.into()), now())
            .await;
        return;
    }

    let outcome = match translate::to_instruction(&record.intent) {
        Err(err) => Outcome::Failed(err.to_string()),
        Ok(instruction) => match device.run(&instruction).await {
            Ok(value) => Outcome::Succeeded(dto::to_dto(value)),
            Err(err) => Outcome::Failed(err.to_string()),
        },
    };
    report(drain, &record.device, record.id, outcome).await;
}

/// Every member of a batch, as one group run.
///
/// This is the whole point of the rendezvous. [`DeviceGroup::run`] spawns every
/// member's exchange before awaiting any, so the members act *in unison* — which
/// is a stronger property than "each was dispatched at about the same time", and
/// the one a device group needs. Running the members from one task,
/// through one group, is what makes it true; N tasks each running their own row
/// would go out in whatever order the scheduler chose.
///
/// The group is built ad hoc from the records rather than looked up by id,
/// because the batch is not the group: a group can be addressed many times, and
/// a batch may be a *subset* of one when `DispatchReady` fired on a partially
/// arrived device group. What must be dispatched is exactly the rows that were
/// claimed.
async fn dispatch_batch(
    registry: &Registry,
    drain: &dyn WriteDrain,
    batch: &BatchId,
    records: Vec<WriteRecord>,
) {
    // Think: translate once from the first record, since every row came from one request,
    // then settle each member by its own result so a partial failure stays per member.
    let Some(first) = records.first() else {
        return;
    };
    // Every member, for the warnings below: a batch is about all of them, and
    // the span's `device` is only the member whose loop happened to claim it.
    let devices = records
        .iter()
        .map(|record| record.device.as_str())
        .collect::<Vec<_>>()
        .join(",");

    // Translated once: every row of a batch carries the same intent, because
    // they were expanded from one request. A per-record translation would be
    // the same work N times and would leave open the question of what to do if
    // two of them disagreed.
    let instruction = match translate::to_instruction(&first.intent) {
        Ok(instruction) => instruction,
        Err(err) => {
            warn!(%batch, devices, %err, "batch {batch} for devices {devices} could not be translated");
            settle_all(drain, &records, |_| Outcome::Failed(err.to_string())).await;
            return;
        }
    };

    let mut members = Vec::with_capacity(records.len());
    for record in &records {
        match registry.device(&record.device) {
            Some(device) => members.push(device),
            None => {
                // The catalog admitted a member the registry does not hold, so
                // the two disagree about the device set. Failing the batch is
                // the only honest answer: dispatching the rest would start
                // part of a device group under a policy that may well have been
                // `FailBatch`.
                let reason = format!("member '{}' is not in the registry", record.device);
                warn!(
                    %batch,
                    devices,
                    reason,
                    "batch {batch} for devices {devices} names a device the registry does not hold"
                );
                settle_all(drain, &records, |_| Outcome::Failed(reason.clone())).await;
                return;
            }
        }
    }

    let group = DeviceGroup::new(batch.clone(), members);
    match group.run(&instruction).await {
        Ok(values) => {
            let by_device: BTreeMap<&str, &Value> =
                values.iter().map(|(id, v)| (id.as_str(), v)).collect();
            settle_all(drain, &records, |record| {
                match by_device.get(record.device.as_str()) {
                    Some(value) => Outcome::Succeeded(dto::to_dto((*value).clone())),
                    // `run` promises one value per member on success, so this
                    // is unreachable rather than a case with a right answer.
                    None => Outcome::Failed("the group returned no value for this member".into()),
                }
            })
            .await;
        }
        Err(error) => {
            // A partial failure is surfaced per member, not collapsed: the
            // members that succeeded *did* run, and reporting them as failed
            // would tell an operator to restart a recorder that is already
            // recording.
            warn!(
                %batch,
                devices,
                %error,
                "batch {batch} for devices {devices} failed for at least one member"
            );
            let failed: BTreeMap<&str, String> = error
                .failures
                .iter()
                .map(|(id, e)| (id.as_str(), e.to_string()))
                .collect();
            settle_all(drain, &records, |record| {
                match failed.get(record.device.as_str()) {
                    Some(reason) => Outcome::Failed(reason.clone()),
                    None => Outcome::Succeeded(ReadValue::Ack(format!(
                        "{} accepted as part of batch {batch}",
                        record.device
                    ))),
                }
            })
            .await;
        }
    }
}

/// Settle every row of a batch, deciding each one's outcome from the record.
async fn settle_all(
    drain: &dyn WriteDrain,
    records: &[WriteRecord],
    outcome_for: impl Fn(&WriteRecord) -> Outcome,
) {
    for record in records {
        report(
            drain,
            &record.device,
            record.id.clone(),
            outcome_for(record),
        )
        .await;
    }
}

/// Record one outcome, warning about the failure and about a failure to record
/// it — two different problems that would otherwise share a line.
///
/// `device` is the record's own device rather than the loop's: in a batch, the
/// loop that claimed it is one member of several.
async fn report(drain: &dyn WriteDrain, device: &str, id: WriteId, outcome: Outcome) {
    // Think: two warnings on purpose: one for the failed write, one for a failure to record
    // the outcome, so the two problems never share a log line.
    if let Outcome::Failed(ref reason) = outcome {
        warn!(device, write = %id, reason, "write {id} to device {device} failed");
    }
    if let Err(err) = drain.settle(id.clone(), outcome, now()).await {
        warn!(
            device,
            write = %id,
            %err,
            "could not record the outcome of write {id} to device {device}"
        );
    }
}

/// Decide what to do with writes a previous process left `InFlight`.
///
/// Delivery to a device is at-least-once: a process that dies after
/// [`Device::run`] returns and before `settle` lands leaves a write claimed
/// with the device already changed. This narrows that to at-most-once *effect*
/// for the three intents where a repeat is not harmless.
///
/// Metadata and setting writes are replayed, because writing the same value
/// twice is the same as writing it once. A lifecycle command is *not* replayed
/// blindly: the device is asked what it is doing, and the answer settles the
/// write without a second attempt. A reboot is never replayed and cannot be
/// verified — no query reads a boot count — so it is failed, and
/// `sismatic_store::outbox::retryable` makes that failure terminal.
///
/// A replay is spelled as [`Outcome::Failed`] rather than a requeue method of
/// its own. That is not a lie about what happened — the attempt genuinely did
/// not complete — and the port already says a failed outcome is "retryable if
/// `attempts < max_attempts`; the adapter decides". So the adapter puts the
/// record back at the *front* of the device's queue, which preserves FIFO, and
/// spends one unit of the retry budget rather than looping across restarts
/// forever. A write whose budget is exhausted lands in the dead-letter state
/// instead, where an operator can see it.
async fn recover(device: &Device, drain: &dyn WriteDrain, reconcile: &dyn Reconcile) {
    // Principle: at-most-once effect (idempotence by intent): writes that are safe to repeat are
    // replayed, lifecycle verbs are settled from one read of the device, and a reboot is failed.
    let Ok(stranded) = drain.in_flight(device.id().to_string()).await else {
        warn!(
            "could not read the writes a previous process left in flight for device {}",
            device.id()
        );
        return;
    };
    if stranded.is_empty() {
        return;
    }
    warn!(
        stranded = stranded.len(),
        "writes for device {} were left in flight by a previous process",
        device.id()
    );

    // One exchange for the whole batch: every decision below reads the same
    // state, and asking once per record would be the same question repeated.
    let observed = observe_state(device, reconcile).await;

    for record in stranded {
        let outcome = match (&record.intent, observed) {
            (Intent::SetMetadata { .. } | Intent::SetSetting { .. }, _) => Outcome::Failed(
                "left in flight by a previous process; replayed, because writing the same \
                 value twice is the same as writing it once"
                    .into(),
            ),
            // Above the wildcards on purpose: without this arm a stranded reboot
            // fell into them and read as an ordinary failure.
            (Intent::Reboot, _) => Outcome::Failed(
                "left in flight by a previous process; a reboot is never replayed, and \
                 whether it took effect cannot be read back"
                    .into(),
            ),
            // Undecidable, so it is reported rather than guessed at. An
            // operator can resubmit; a second start against a device whose
            // behaviour on a duplicate is unattested cannot be taken back.
            (_, None) => Outcome::Failed(
                "left in flight by a previous process and the device did not answer".into(),
            ),
            // The effect the write asked for exists, so the write is done.
            // `is_recording` is true of `Paused` as well as `Started`: a start
            // that landed and was then paused still landed.
            (Intent::StartRecording, Some(state)) if state.is_recording() => {
                Outcome::Succeeded(ReadValue::State(dto::state_to_dto(state)))
            }
            (Intent::StopRecording, Some(state @ RecordingState::Stopped)) => {
                Outcome::Succeeded(ReadValue::State(dto::state_to_dto(state)))
            }
            (Intent::PauseRecording, Some(state @ RecordingState::Paused)) => {
                Outcome::Succeeded(ReadValue::State(dto::state_to_dto(state)))
            }
            (_, Some(_)) => Outcome::Failed(
                "left in flight by a previous process; the device state does not show the \
                 command took effect"
                    .into(),
            ),
        };
        if let Err(err) = drain.settle(record.id, outcome, now()).await {
            warn!(
                %err,
                "could not settle a write left in flight for device {}",
                device.id()
            );
        }
    }
}

/// Ask the device what it is doing and fold the answer into the desired
/// recording state.
async fn observe_state(device: &Device, reconcile: &dyn Reconcile) -> Option<RecordingState> {
    // Think: fold every successful read into the desired state through `Reconcile`, and ignore
    // a failure to fold or a stale answer, since the caller acts on the returned state either
    // way. The fencing token is taken before the read, for the reason on `Reconcile`.
    let token = reconcile.fencing_token(device.id().to_string()).await.ok();
    let value = device.run(&Query::RunningState.instruction()).await.ok()?;
    let state = value.as_state()?;
    if let Some(token) = token {
        let _ = reconcile
            .reconcile(device.id().to_string(), token, dto::state_to_dto(state))
            .await;
    }
    Some(state)
}

fn now() -> Timestamp {
    Timestamp(Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use sismatic_core::devices::config::{DeviceConfig, Resolved};
    use sismatic_core::devices::connector::fake::CountingConnector;
    use sismatic_core::devices::transport::fake::FakeTransport;
    use sismatic_store_memory::MemoryOutbox;

    use super::*;

    fn device_config(id: &str) -> DeviceConfig {
        DeviceConfig {
            id: id.into(),
            host: "10.0.0.1".into(),
            port: 22023,
            username: "admin".into(),
            password: "extron".into(),
            connect_timeout: Duration::from_millis(200),
            exchange_timeout: Duration::from_millis(200),
            eager: false,
            sis_keepalive: None,
            eager_retry: None,
            cold_backoff: None,
            uuid: sismatic_core::devices::config::Uuid::nil(),
            disabled_fields: BTreeSet::new(),
            auto_disable_after: 0,
            self_heal: None,
        }
        .derive_uuid()
    }

    /// A relay over a registry of `ids`, draining an outbox nothing submits to.
    ///
    /// The drain rate is deliberately long: these tests are about which *tasks*
    /// exist, and a fast rate would only add empty queue polls to reason about.
    fn relay_over(ids: &[&str]) -> (Arc<Registry>, RelayHandle) {
        let connector = Arc::new(CountingConnector::new(|| {
            FakeTransport::with_reads(["2.11\r\n"; 8])
        }));
        let registry = Arc::new(Registry::build(
            ids.iter().map(|id| device_config(id)).collect(),
            vec![],
            connector,
        ));
        let outbox = Arc::new(MemoryOutbox::with_max_attempts(1));
        let drain: DynWriteDrain = outbox.clone();
        let reconcile: DynReconcile = outbox;
        let handle = spawn(
            Arc::clone(&registry),
            drain,
            reconcile,
            RelayConfig {
                poll: fixed(Duration::from_secs(3600)),
            },
        );
        (registry, handle)
    }

    /// A device whose every connection answers `reply` to each exchange.
    fn answering(id: &str, reply: &'static str) -> Device {
        let connector = Arc::new(CountingConnector::new(move || {
            FakeTransport::with_reads([reply; 4])
        }));
        Device::new(device_config(id), connector)
    }

    /// Submit a reboot to an idle `device` and claim it, as the relay would.
    #[expect(
        clippy::disallowed_types,
        reason = "the test submits the write the HTTP side would; the relay itself may not"
    )]
    async fn claimed_reboot(outbox: &MemoryOutbox, device: &str) -> WriteRecord {
        use sismatic_store::outbox::{Submission, WriteSubmit};
        outbox
            .submit(Submission {
                ids: vec!["reboot".into()],
                targets: vec![device.into()],
                group: None,
                batch: None,
                barrier: None,
                intent: Intent::Reboot,
                at: now(),
                idempotency_key: None,
            })
            .await
            .expect("an idle device admits a reboot");
        match outbox.claim_next(device.into(), now()).await.unwrap() {
            Some(Claim::One(record)) => record,
            other => panic!("expected the reboot, got {other:?}"),
        }
    }

    #[expect(
        clippy::disallowed_types,
        reason = "the test reads the write log the HTTP side reads; the relay itself may not"
    )]
    async fn status(outbox: &MemoryOutbox) -> sismatic_api_types::WriteStatus {
        use sismatic_store::outbox::WriteLog;
        outbox.write("reboot".into()).await.unwrap().unwrap().status
    }

    /// A recording started from the front panel after the reboot was admitted.
    /// The device is asked first, and the reboot never reaches it.
    #[tokio::test]
    async fn a_reboot_is_withheld_from_a_device_that_started_recording() {
        let outbox = MemoryOutbox::with_max_attempts(3).with_backoff(Duration::ZERO);
        let record = claimed_reboot(&outbox, "dev").await;

        // Every exchange answers "recording", including the one a reboot would
        // be: had it been sent, its parser would never have matched.
        dispatch_alone(&answering("dev", "1\r\n"), &outbox, &outbox, record).await;

        assert_eq!(
            status(&outbox).await,
            sismatic_api_types::WriteStatus::Failed {
                reason: "a recording was in progress when this write reached the device".into()
            }
        );
    }

    /// A reboot a previous process left in flight is failed, and the failure
    /// is terminal: with budget to spare it is still not put back in the queue.
    #[tokio::test]
    async fn a_stranded_reboot_is_failed_and_never_requeued() {
        let outbox = MemoryOutbox::with_max_attempts(3).with_backoff(Duration::ZERO);
        claimed_reboot(&outbox, "dev").await;

        recover(&answering("dev", "0\r\n"), &outbox, &outbox).await;

        assert!(
            matches!(
                status(&outbox).await,
                sismatic_api_types::WriteStatus::Failed { .. }
            ),
            "{:?}",
            status(&outbox).await
        );
        assert_eq!(
            outbox.claim_next("dev".into(), now()).await.unwrap(),
            None,
            "nothing is left to claim"
        );
    }

    #[tokio::test]
    async fn one_task_per_device_at_startup() {
        let (_registry, relay) = relay_over(&["a", "b"]);
        assert_eq!(relay.running.len(), 2);
        relay.shutdown().await;
    }

    /// The property a reload rests on: a device that did not change keeps its
    /// task — and with it the per-device FIFO ordering that task solely owns.
    #[tokio::test]
    async fn re_applying_the_same_fleet_keeps_every_task() {
        let (registry, mut relay) = relay_over(&["a", "b"]);
        let before: Vec<String> = relay.running.keys().cloned().collect();

        registry.apply(Resolved {
            devices: vec![device_config("a"), device_config("b")],
            groups: vec![],
        });
        let change = relay.apply();

        assert_eq!(change.unchanged, 2);
        assert_eq!(
            change,
            RelayChange {
                unchanged: 2,
                ..RelayChange::default()
            }
        );
        assert_eq!(relay.running.keys().cloned().collect::<Vec<_>>(), before);
        relay.shutdown().await;
    }

    #[tokio::test]
    async fn a_device_added_to_the_fleet_gains_a_task() {
        let (registry, mut relay) = relay_over(&["a"]);

        registry.apply(Resolved {
            devices: vec![device_config("a"), device_config("b")],
            groups: vec![],
        });
        let change = relay.apply();

        assert_eq!(change.started, 1);
        assert_eq!(change.unchanged, 1);
        assert!(relay.running.contains_key("b"));
        relay.shutdown().await;
    }

    #[tokio::test]
    async fn a_device_removed_from_the_fleet_loses_its_task() {
        let (registry, mut relay) = relay_over(&["a", "goner"]);

        registry.apply(Resolved {
            devices: vec![device_config("a")],
            groups: vec![],
        });
        let change = relay.apply();

        assert_eq!(change.stopped, 1);
        assert_eq!(change.unchanged, 1);
        assert!(!relay.running.contains_key("goner"));
        // Cooperative: the departed task was told to stop, and the drain here is
        // what waits for it. A shutdown that hangs means the cancel never
        // reached it.
        tokio::time::timeout(Duration::from_secs(2), relay.shutdown())
            .await
            .expect("the departed task should have been cancelled");
    }

    /// A replaced device — same id, edited config — must be rebound. Left alone,
    /// the task would go on dispatching writes down a connection the registry no
    /// longer hands out.
    #[tokio::test]
    async fn a_replaced_device_is_rebound_to_the_new_handle() {
        let (registry, mut relay) = relay_over(&["edited"]);
        let before = relay.running["edited"].device;

        registry.apply(Resolved {
            devices: vec![
                DeviceConfig {
                    connect_timeout: Duration::from_secs(30),
                    ..device_config("edited")
                }
                .derive_uuid(),
            ],
            groups: vec![],
        });
        let change = relay.apply();

        assert_eq!(change.rebound, 1);
        assert_eq!(change.started, 0, "a rebind is charged once, not twice");
        assert_eq!(change.unchanged, 0);
        assert_ne!(
            relay.running["edited"].device, before,
            "the task should be bound to the replacement"
        );
        relay.shutdown().await;
    }
}
