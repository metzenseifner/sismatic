//! The server runtime. Given an already-resolved [`ServerConfig`] and an
//! already-loaded device set, it starts both sides of the system on the caller's
//! Tokio runtime and runs until `shutdown` completes.
//!
//! - the **poll side**, [`sismatic_sync::spawn`], which polls devices through
//!   `sismatic-core` and persists what it reads through a [`DynWriteStore`];
//! - the **HTTP side**, [`sismatic_http_api::run`], which answers questions
//!   about what was persisted through a [`DynReadStore`], and records requests
//!   to change a device through a `WriteSubmit`;
//! - the **relay side**, [`sismatic_intent_relay::spawn`], which drains those
//!   recorded requests and applies them to devices;
//! - the **sweeper**, [`lifecycle::spawn`], which bounds what the store keeps —
//!   the one of the four that talks to no device at all, and the reason it
//!   lives in this crate rather than in one of its own.
//!
//! The three sides meet at the store's ports and nowhere else. That is what
//! lets the HTTP side accept a write without being able to name a `Device`: it
//! appends an intent, and the relay performs it. The poll side and the relay
//! are the two that may name a `Device`. They share the device registry and,
//! of the store's ports, only `Reconcile`, through which each folds an observed
//! recording state into the outbox. This function is the only place that knows
//! the store behind `DynReadStore` and `DynWriteStore` is one object, and the
//! outbox behind the five outbox ports is another.
//!
//! Alongside the write side it runs [`SisKeepalive`], core's keep-warm
//! supervisor, which opens and holds a connection to every device the devices
//! file marks `eager`. Without it those settings resolve out of the devices
//! document and are then read by nobody, and the first poll of every field
//! races to open the same connection.
pub mod configuration;
pub mod dynamic;
pub mod fleet;
pub mod lifecycle;
pub mod schema;
pub mod status;
pub mod telemetry;
pub mod units;

use std::net::TcpListener;
use std::sync::Arc;

use chrono::{SecondsFormat, Utc};
use sismatic_api_types::{
    Barrier as ApiBarrier, ConnectionStatus, DeviceSummary, FieldCatalog, GroupSummary,
    InstructionSummary, Timestamp, WritesCatalog,
};
use sismatic_core::devices::config::{
    Barrier, DeviceConfig, GroupConfig, RawConfig, resolve_config,
};
use sismatic_core::devices::placement::{PlacedConnector, Placement};
use sismatic_core::devices::registry::Registry;
use sismatic_core::devices::sis_keepalive::SisKeepalive;
use sismatic_core::devices::transport::ssh::RusshConnector;
use sismatic_core::protocol::instructions::commands::Command;
use sismatic_core::protocol::instructions::query::Query;
use sismatic_core::protocol::instructions::register::Register;
use sismatic_core::protocol::instructions::setting::Setting;
use sismatic_http_api::{DynLiveConfig, Ports, ServerHandle, Stamp};
use sismatic_store::group::DynGroupState;
use sismatic_store::lifecycle::DynLifecycle;
use sismatic_store::outbox::{DynReconcile, DynWriteDrain, DynWriteLog, DynWriteSubmit};
use sismatic_store::{DynDeviceCatalog, DynDeviceStatus};
use sismatic_store::{DynReadStore, DynWriteStore};
use sismatic_store_memory::{MemoryCatalog, MemoryOutbox, MemoryStore};
use tokio::task::JoinHandle;
use tracing::{info, instrument, warn};
use uuid::Uuid;

use crate::configuration::{ConfigSource, ServerConfig};
use crate::dynamic::LiveSettings;
use crate::status::RegistryStatus;

/// Start the "sync" write-side and the read-side "http-api", and run until
/// `shutdown` resolves — or until the server stops on its own — then stop the
/// poll loops.
///
/// `cfg` is what to run under and `source` is where it came from. Both, because
/// they answer different questions and only the caller has each: the resolved
/// value is what starts the tasks, and the source is what
/// `POST /v1/config/reload` reads again — see [`dynamic`] for the whole of how a
/// change travels from a request to a running loop.
/// `devices` is the devices document *as written*, not the resolved fleet.
///
/// Resolution happens here, once, because the raw form has to survive startup:
/// a device added through `POST /v1/inventory/devices` inherits `[defaults]`
/// exactly as one in the file does, and the only way to guarantee that is to
/// amend this document and put it back through the one function that resolves
/// it. See [`fleet::LiveFleet`].
///
/// `placement` moves where each device is *dialed* — and nothing else; see
/// [`sismatic_core::devices::placement`]. [`Placement::default`] dials every
/// device where the document puts it.
pub async fn run(
    cfg: ServerConfig,
    source: ConfigSource,
    devices: RawConfig,
    placement: Placement,
    shutdown: impl Future<Output = ()>,
) -> Result<(), std::io::Error> {
    let resolved = resolve_config(devices.clone()).map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("resolving the devices config: {e}"),
        )
    })?;
    // Principle: composition root (Seemann): the only crate that names concrete adapters; each
    // is cast to the `Dyn*` port its holder needs, so a holder cannot reach another capability.
    // The budget is handed to the store rather than to the sweeper, because it
    // is enforced on the write path: a cap that only held at sweep time would
    // give a burst the whole interval to exhaust the machine. What the sweeper
    // gets is the other axis — the retention window — plus the reading that
    // says whether the budget is having to do the window's job.
    let store = MemoryStore::with_budget(cfg.store.max_memory);
    let read: DynReadStore = Arc::new(store.clone());
    let lifecycle: DynLifecycle = Arc::new(store.clone());
    let write: DynWriteStore = Arc::new(store.clone());

    // One object, five capabilities. Only this function knows they are the
    // same value — the same arrangement the three store ports above already
    // use, and the reason neither side can perform the other's half by
    // accident: the HTTP surface holds a handle that can only append and read,
    // the relay one that can drain and reconcile, the poll loops one that can
    // only reconcile, the sweeper one that can only prune, and no type admits
    // another's methods.
    //
    // `group_state` is the read-only view of what each device group was last
    // told. It is on the outbox rather than the store because an expectation is
    // write-side belief, recorded inside the same critical section that admits
    // the submission — so there is no write half to hand anyone, and nothing
    // outside `submit` can claim a device group was asked for something.
    let outbox = MemoryOutbox::with_max_attempts(cfg.intent_relay.max_attempts);
    let submit: DynWriteSubmit = Arc::new(outbox.clone());
    let log: DynWriteLog = Arc::new(outbox.clone());
    let group_state: DynGroupState = Arc::new(outbox.clone());
    let drain: DynWriteDrain = Arc::new(outbox.clone());
    let reconcile: DynReconcile = Arc::new(outbox.clone());

    // A sixth handle on the store and a sixth on the outbox, and the only two in
    // this function that are not trait objects. They go to the settings adapter,
    // which needs the two verbs no port carries — re-cap the store, re-budget
    // the retries — for settings that no loop reads and that therefore cannot be
    // published down a channel. Concrete rather than narrowed because there is
    // no narrowing to do: this is the composition root reaching an adapter it
    // built, not a handler being handed a capability. See `dynamic`.
    // A seventh handle on the store and a seventh on the outbox, for the *other*
    // adapter that needs verbs no port carries: a device leaving the fleet has a
    // queue to cancel and, depending on `cleanup_on_remove`, reads to drop. Taken
    // before `LiveSettings::new` consumes its own pair.
    let store_handle = store.clone();
    let outbox_handle = outbox.clone();

    let (settings, wiring) = LiveSettings::new(&cfg, source, store, outbox);
    let settings: DynLiveConfig = Arc::new(settings);

    // Built from the resolved config *before* the registry consumes it: the
    // catalog is the public, secret-free projection of the same device set, and
    // this is the only place both shapes are in scope. `DeviceSummary` has no
    // `username` or `password` field at all, so there is nothing to redact —
    // see `sismatic_api_types::device`.
    let catalog = MemoryCatalog::new(
        resolved.devices.iter().map(summarize).collect(),
        resolved.groups.iter().map(summarize_group).collect(),
    );
    // Cloned rather than re-derived: the inventory adapter keeps the catalog in
    // step with the fleet as devices come and go, and the two must be handles on
    // one object or the read routes would serve a fleet that no longer exists.
    let catalog_port: DynDeviceCatalog = Arc::new(catalog.clone());

    let connector = PlacedConnector::new(
        RusshConnector,
        placement.clone(),
        resolved.devices.iter().map(|device| device.id.as_str()),
    );
    announce_placement(&placement, &connector, &resolved.devices);

    let registry = Arc::new(Registry::build(
        resolved.devices,
        resolved.groups,
        Arc::new(connector),
    ));

    // Over the registry rather than the config: this is the one read whose
    // answer changes without anything being written, which is the whole reason
    // it is a port of its own rather than a field the catalog could fill.
    let status: DynDeviceStatus = Arc::new(RegistryStatus::new(Arc::clone(&registry)));

    // The fleet as something that can change, and the one path allowed to
    // change it. Built here because the HTTP surface takes it as a port, and
    // *before* anything subscribes: a `watch` receiver created after a change
    // reads the current generation with no `changed()` behind it, and would
    // sleep through the very change that made it. Every subscriber below is
    // therefore made from this value, not from a later one.
    let live_fleet = Arc::new(fleet::LiveFleet::new(fleet::Wiring {
        registry: Arc::clone(&registry),
        document: devices,
        catalog,
        outbox: outbox_handle,
        store: store_handle,
        cleanup_on_remove: cfg.store.cleanup_on_remove,
        config_path: cfg.inventory.config_path.clone(),
        runtime_config_path: cfg.inventory.runtime_config_path.clone(),
    }));

    // Bound and built before anything is *started*, so the one failure that is
    // likely here — the port is taken — is reported by a process that has
    // opened no SSH connection and started no poll loop, and has therefore
    // nothing to unwind.
    let listener = TcpListener::bind((cfg.http.host.as_str(), cfg.http.port))?;
    // The socket beside it, under the same rule: bound before anything starts.
    // Held for the rest of this function so the file goes when the server does.
    #[cfg(unix)]
    let mut socket = cfg
        .http
        .socket
        .as_deref()
        .map(SocketFile::bind)
        .transpose()?;
    #[cfg(not(unix))]
    if let Some(path) = &cfg.http.socket {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            format!(
                "http.socket ({}) needs a Unix socket, which this platform does not have",
                path.display()
            ),
        ));
    }
    let server = sismatic_http_api::serve(
        sismatic_http_api::Listeners {
            tcp: listener,
            #[cfg(unix)]
            unix: socket.as_mut().map(SocketFile::take_listener).transpose()?,
        },
        Ports {
            store: read,
            catalog: catalog_port,
            status,
            submit,
            log,
            group_state,
            config: settings,
            inventory: Arc::clone(&live_fleet) as sismatic_http_api::DynLiveInventory,
            // The instruction catalog projected the same way the device set was
            // a few lines up, and for the same reason: the read side may not
            // name a `Query` any more than it may name a `DeviceConfig`, so what
            // crosses the seam is a list of DTOs rather than a dependency edge.
            fields: field_catalog(),
            writes: writes_catalog(),
        },
        stamp(),
    )?;
    let handle = server.handle();

    // Started *before* the poll loops so that for an eager device the first
    // connection is opened by the one task whose job that is, rather than raced
    // for by every field loop at once. It is not a barrier — sync does not wait
    // on it — because it must not be one: a device that is down at startup would
    // then never be polled at all. The two compose through the cold gate instead
    // (see `Device::probe`): this supervisor is what re-dials a down device, and
    // the gate is what stops the poll loops from doing so in between.
    //
    // The guard must outlive the loops it warms connections for — dropping it
    // aborts every task — so it is bound here and dropped explicitly at shutdown.
    let keepalive = SisKeepalive::spawn(&tokio::runtime::Handle::current(), registry.devices());

    let intent_relay = sismatic_intent_relay::spawn(
        Arc::clone(&registry),
        drain,
        Arc::clone(&reconcile),
        sismatic_intent_relay::RelayConfig { poll: wiring.drain },
    );

    let fleet_tasks = fleet::spawn(
        Arc::clone(&registry),
        intent_relay,
        keepalive,
        live_fleet.subscribe(),
    );

    // Started before the poll loops that fill the store, so a process restarting
    // into a long retention window enforces it on the first tick rather than
    // after the first interval of fresh writes.
    let sweeper = lifecycle::spawn(lifecycle, wiring.policy);

    let sync = sismatic_sync::spawn(
        registry,
        write,
        sismatic_sync::SyncConfig {
            // The schedule arrives on a channel rather than as the list `cfg`
            // holds, and the list `cfg` holds is what was published on it a few
            // lines up. Every task that can be re-configured is started from
            // `wiring` for the same reason: what it reads at startup and what it
            // reads after a `PATCH` are then one path, so a setting cannot work
            // at startup and quietly not apply later.
            fields: wiring.schedule,
            // A second subscriber on the same generation channel the fleet
            // reconciler watches. The driver is not driven *by* the reconciler
            // because it owns a supervisor of its own — its loops move with the
            // schedule as well as with the fleet — so both subscribe and neither
            // learns about the fleet through the other.
            fleet: live_fleet.subscribe(),
            // Both reconciliation paths are wired, and they close different
            // gaps. The relay re-reads the state immediately before a metadata
            // write, which is the one intent the freeze protects. This hook
            // keeps the desired recording state honest for a device nobody is
            // writing to, at the cost of nothing: `RUNNING_STATE` is already
            // being polled, and one poll now serves the read side and the
            // write side both.
            reconciler: Some(reconcile),
        },
    );

    let mut serving = tokio::spawn(server);
    let served = tokio::select! {
        joined = &mut serving => {
            // Nothing to stop on the read side — it is already down. Said out
            // loud because the two ways out of this select are worth telling
            // apart in a log: this one is a failure, the other is an operator.
            info!("the http server stopped on its own");
            joined.expect("the http server task")
        }
        () = shutdown => stop_http(handle, serving).await,
    };

    // Stopped first among the tasks, and it is the one whose order does not
    // matter: nothing waits on a sweep, and the data it would have deleted is
    // about to go with the process. Stopping it here keeps it from competing for
    // the store's locks with the drain below, which does have work to finish.
    sweeper.shutdown().await;

    // Order matters, and it is the reverse of startup. The HTTP server is
    // already down, so no new intent can arrive; draining the relay next lets
    // every accepted write reach its device before the process exits.
    // Draining sync first would only add poll traffic the relay then queues
    // behind.
    //
    // The relay and the keepalive now go together, because the fleet reconciler
    // owns them both. It stops the keepalive before the drain for the reason
    // this function used to: keeping connections warm is pointless on the way
    // out, and a probe starting now would only add an SSH exchange for the
    // drain to wait behind.
    fleet_tasks.shutdown().await;

    // Instrumented by the driver itself (`sync_shutdown`), which is where the
    // number of loops being drained is known.
    sync.shutdown().await;
    #[cfg(unix)]
    drop(socket);
    served
}

/// A Unix socket the server listens on, and the file that names it.
///
/// Dropping it removes the file, so a server that stops cleanly leaves no
/// socket behind for the next start to wonder about. One that dies leaves it,
/// which is why [`bind`](Self::bind) clears a stale one first.
#[cfg(unix)]
#[derive(Debug)]
struct SocketFile {
    path: std::path::PathBuf,
    listener: Option<std::os::unix::net::UnixListener>,
}

#[cfg(unix)]
impl SocketFile {
    /// Bind `path`, after clearing a socket a dead process left there.
    ///
    /// What is cleared is narrow on purpose. A path that is not a socket is
    /// refused rather than deleted, because a typo in `http.socket` must not
    /// remove somebody's file. A socket that still accepts a connection is
    /// refused too: another server is running on it, and taking its path would
    /// strand its clients.
    ///
    /// The file is created with mode `0660`. Who may connect is then the
    /// socket's owner and group, as for `docker.sock`.
    fn bind(path: &std::path::Path) -> std::io::Result<Self> {
        use std::io::{Error, ErrorKind};
        use std::os::unix::fs::{FileTypeExt, PermissionsExt};
        use std::os::unix::net::{UnixListener, UnixStream};

        match std::fs::symlink_metadata(path) {
            Ok(meta) if !meta.file_type().is_socket() => {
                return Err(Error::new(
                    ErrorKind::AlreadyExists,
                    format!(
                        "http.socket {} exists and is not a socket; refusing to replace it",
                        path.display()
                    ),
                ));
            }
            Ok(_) => {
                if UnixStream::connect(path).is_ok() {
                    return Err(Error::new(
                        ErrorKind::AddrInUse,
                        format!(
                            "http.socket {} is in use by another running server",
                            path.display()
                        ),
                    ));
                }
                std::fs::remove_file(path)?;
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let listener = UnixListener::bind(path).map_err(|e| {
            // The OS's own words name neither the setting nor the path, and
            // the commonest cause, a path over the kernel's limit, reads as
            // "path must be shorter than SUN_LEN".
            let hint = if e.kind() == ErrorKind::InvalidInput {
                "; a socket path is limited to about 100 bytes (104 on macOS, 108 on Linux), \
                 so choose a shorter one, such as /run/sismatic/sismatic.sock"
            } else {
                ""
            };
            Error::new(
                e.kind(),
                format!("http.socket {}: {e}{hint}", path.display()),
            )
        })?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))?;
        info!(socket = %path.display(), "serving on a unix socket");
        Ok(Self {
            path: path.to_path_buf(),
            listener: Some(listener),
        })
    }

    /// The listener, handed to the HTTP server, which owns it from then on.
    /// The file stays this value's to remove.
    fn take_listener(&mut self) -> std::io::Result<std::os::unix::net::UnixListener> {
        self.listener.take().ok_or_else(|| {
            std::io::Error::other("the unix socket listener was already handed over")
        })
    }
}

#[cfg(unix)]
impl Drop for SocketFile {
    fn drop(&mut self) {
        // Best effort: the process is on its way out, and a file left behind
        // is cleared by the next start.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Project a device's config onto the secret-free summary the API serves.
///
/// `status` is [`ConnectionStatus::Unknown`], and stays that way: the catalog
/// is a snapshot of *configuration* taken before anything connects, so it has
/// nothing else it could truthfully say. The live value comes from
/// [`RegistryStatus`] and is overlaid by the two device routes — which is why
/// this is a second port rather than a field this function could fill.
/// Say, once and loudly, that devices are not being dialed where the document
/// says — and where each one is.
///
/// A `warn!` for the same reason the persisted-state notice in `main` is one:
/// a server dialing `127.0.0.1` while its API reports `10.0.150.1` is
/// correct, and is also exactly the kind of correct that costs an afternoon if
/// nobody said so.
fn announce_placement<C>(
    placement: &Placement,
    connector: &PlacedConnector<C>,
    devices: &[DeviceConfig],
) {
    // Think: silent when placement is the identity; otherwise one `warn` and one line per
    // device pairing the declared address with the dialed one.
    if placement.is_identity() {
        return;
    }
    warn!(
        device_host = placement.host.as_deref(),
        device_port_base = placement.port_base,
        "devices are dialed at overridden addresses; the API and any persisted state \
         still report the devices file's own"
    );
    for device in devices {
        let (host, port) = connector.address_of(device);
        info!(
            id = %device.id,
            declared = %format_args!("{}:{}", device.host, device.port),
            dialed = %format_args!("{host}:{port}"),
            "device placement"
        );
    }
}

pub(crate) fn summarize(config: &DeviceConfig) -> DeviceSummary {
    // Principle: configuration and observation stay apart: `status` is `Unknown` and
    // `auto_disabled_fields` empty here; the device routes overlay both from `DeviceStatus`.
    DeviceSummary {
        id: config.id.clone(),
        uuid: config.uuid.to_string(),
        host: config.host.clone(),
        port: config.port,
        eager: config.eager,
        status: ConnectionStatus::Unknown,
        // Configuration, so it belongs here: a declared veto is in the devices
        // file and is knowable before anything connects. Sorted already — the
        // config layer holds it in a `BTreeSet` — which is what lets a rendered
        // page diff cleanly between requests.
        disabled_fields: config.disabled_fields.iter().cloned().collect(),
        // Observation, so it is *not* knowable here and is left empty for the
        // device routes to overlay from `DeviceStatus`. The same split
        // `status` above is subject to, and for the same reason: this function
        // runs before the process has spoken to a device.
        auto_disabled_fields: Vec::new(),
    }
}

/// Project a group's config onto the summary the API serves and the outbox
/// arms its barrier from.
///
/// The barrier policy crosses the seam here, and this is the only place the two
/// spellings of it meet: `core` parses the config into its own [`Barrier`] and
/// the outbox enforces the wire [`ApiBarrier`], because neither crate can see
/// the other. The match below is wildcard-free, so a third policy is a build
/// error at this seam rather than a silent mapping onto an existing one — the
/// same drift sentinel `sismatic_translate` uses for every device-to-wire
/// mapping.
///
/// [`ApiBarrier`]: sismatic_api_types::Barrier
pub(crate) fn summarize_group(config: &GroupConfig) -> GroupSummary {
    // Principle: total, wildcard-free match (algebraic data types): a new `Barrier` in core
    // fails to compile here until it has a wire name.
    GroupSummary {
        id: config.id.clone(),
        members: config.device_ids.clone(),
        barrier_timeout_secs: config.barrier_timeout.as_secs(),
        barrier: match config.barrier {
            Barrier::DispatchReady => ApiBarrier::DispatchReady,
            Barrier::FailBatch => ApiBarrier::FailBatch,
        },
    }
}

/// Project one instruction enum's catalog onto the summaries the API serves.
///
/// A macro rather than a function, because the four catalogs share every method
/// this needs — `ALL`, `name`, `accepted`, `description` — and share no *trait*
/// that names them: `#[catalog]` generates them as inherent methods on
/// four unrelated enums. The alternatives are a trait added to `core` purely so
/// this one call site can be generic, or four near-identical functions; a macro
/// over the four is the smaller of the three, and it inherits the property that
/// matters from `ALL`, which is that nothing here can list a subset. A variant
/// added to any of the four appears in the published catalog with no edit.
///
/// The canonical name is dropped from `aliases` — [`accepted`] yields it first,
/// and a summary that repeated its own `name` in its synonym list would read as
/// though the field had one more spelling than it does.
///
/// [`accepted`]: sismatic_core::protocol::instructions::query::Query::accepted
macro_rules! summarize_catalog {
    ($Enum:ty) => {
        <$Enum>::ALL
            .iter()
            .map(|instruction| InstructionSummary {
                name: instruction.name().to_owned(),
                aliases: instruction.accepted()[1..]
                    .iter()
                    .map(|alias| (*alias).to_owned())
                    .collect(),
                description: instruction.description().to_owned(),
            })
            .collect()
    };
}

/// Every field a read can be asked for, as `GET /v1/reads` serves it.
///
/// Catalog order rather than sorted by name, which is the opposite of what
/// [`MemoryCatalog`](sismatic_store_memory::MemoryCatalog) does to the device
/// set — and for a reason that does not apply here. The device list is sorted
/// because its input order is an accident of a file, so a rendered index would
/// otherwise diff against nothing stable. This list's order is a compile-time
/// constant and so is already stable, and it is the order the catalog was
/// *written* in: the three stream names sit together, the six RTMP live states
/// sit together, and alphabetizing would interleave them with `SNMP_STATE`.
fn field_catalog() -> FieldCatalog {
    FieldCatalog {
        fields: summarize_catalog!(Query),
    }
}

/// Everything a write can name, as `GET /v1/writes` serves it.
///
/// Three catalogs, kept apart because the API keeps them apart: a metadata
/// register is refused by the settings route and vice versa, which is what stops
/// the recording freeze from being sidestepped (see
/// `sismatic_intent_relay::translate`). Merging them here would advertise a
/// single list of names, half of which each write route refuses.
fn writes_catalog() -> WritesCatalog {
    // Think: one `summarize_catalog!` per write family, so each list is read off core's own
    // catalog rather than restated.
    WritesCatalog {
        commands: summarize_catalog!(Command),
        metadata: summarize_catalog!(Register),
        settings: summarize_catalog!(Setting),
    }
}

/// The two instruction catalogs, as `GET /v1/reads` and `GET /v1/writes`
/// serve them.
///
/// Public for `sismatic-server --catalogs`, which prints them without starting
/// anything, so a client generated from this binary (the Python SDK's field
/// names) reads the names the server it ships with accepts.
#[must_use]
pub fn instruction_catalogs() -> (FieldCatalog, WritesCatalog) {
    (field_catalog(), writes_catalog())
}

/// The real id-and-instant source the write handlers are given.
///
/// The one place in the process that decides what a fresh write id looks
/// like. A v4 UUID because an id travels in a `Location` header and in a
/// client's retry logic, so it has to be unguessable enough not to be typed by
/// hand and unique without a coordinator.
///
/// Lives here rather than in `sismatic-http-api` so that crate needs neither
/// `uuid` nor a clock — see [`Stamp`]'s docs for what that buys its tests.
fn stamp() -> Stamp {
    // Think: the same millisecond RFC 3339 rendering the relay and the sync driver use, so the
    // outbox can compare timestamps as strings.
    Stamp::new(|| {
        (
            Uuid::new_v4().to_string(),
            // The same rendering the relay and the sync driver use, which is
            // what lets the outbox compare a `not_before` against a claim time
            // as plain strings.
            Timestamp(Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)),
        )
    })
}

/// Stop the read side and wait for it to finish serving.
///
/// A named function, rather than the body of the `select!` arm it was lifted
/// out of, so that [`macro@instrument`] has an item to attach to: the macro
/// wraps a function's future in a span, and an inline block is not a function.
/// The span is what makes the drain *measurable* — it opens when the signal
/// lands and closes when the last in-flight request has been answered, so the
/// formatter's `elapsed_milliseconds` on close is the drain time, which is the
/// number an operator tuning a stop timeout actually needs. No amount of
/// `info!` at either end gives that without the reader subtracting timestamps.
///
/// `skip_all` because neither argument is a value worth recording: [`JoinHandle`]
/// would render as an opaque task id, and [`ServerHandle`] does not implement
/// `Debug` at all — the macro records every argument unless told otherwise, so
/// omitting this would not compile.
#[instrument(name = "http_shutdown", skip_all)]
async fn stop_http(
    handle: ServerHandle,
    serving: JoinHandle<Result<(), std::io::Error>>,
) -> Result<(), std::io::Error> {
    // Think: `stop(true)` drains, so in-flight requests finish before the server task is
    // awaited.
    info!("shutdown signal received; draining in-flight requests");
    // `true` drains: in-flight requests get to finish rather than losing a
    // response to a connection closed mid-write.
    handle.stop(true).await;
    let served = serving.await.expect("the http server task");
    info!("the http server stopped");
    served
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    /// One catalog's worth of the assertion below: same length, same order, same
    /// names, and every published spelling resolves back to the instruction it
    /// was projected from.
    ///
    /// The round trip is the half worth having. Length and order would pass for
    /// a projection that published `description` where `name` belongs — a body
    /// full of prose that no route accepts — whereas `from_str` is the very
    /// lookup the relay and the sync driver perform, so a name that survives it
    /// is a name the rest of the system will honour.
    macro_rules! assert_covers {
        ($Enum:ty, $published:expr) => {{
            let published: &[InstructionSummary] = &$published;
            assert_eq!(
                published.len(),
                <$Enum>::ALL.len(),
                "the published catalog is not core's",
            );

            for (instruction, summary) in <$Enum>::ALL.iter().zip(published) {
                assert_eq!(summary.name, instruction.name(), "out of catalog order");
                assert_eq!(summary.description, instruction.description());

                let aliases: Vec<&str> = summary.aliases.iter().map(String::as_str).collect();
                assert_eq!(
                    aliases,
                    &instruction.accepted()[1..],
                    "{} publishes the wrong synonyms",
                    instruction.name(),
                );

                // Every spelling this server advertises is one it will accept
                // back — a caller that pastes a name out of the catalog into a
                // URL must not be told there is no such field.
                for spelling in std::iter::once(&summary.name).chain(&summary.aliases) {
                    assert_eq!(
                        <$Enum>::from_str(spelling).map(|i| i.name()).ok(),
                        Some(instruction.name()),
                        "'{spelling}' is published but does not resolve to {}",
                        instruction.name(),
                    );
                }
            }
        }};
    }

    /// The half of the exploratory routes that only this crate can check.
    ///
    /// `sismatic-http-api` pins that whatever `run` was handed is what the two
    /// scope roots serve, and it cannot do more than that: it may not name a
    /// `Query`, which is the whole point of the seam. This is the other side —
    /// that what it is handed is core's catalog entire — and it is the assertion
    /// a shipped API depends on, since a projection that quietly dropped the
    /// RTMP fields would leave every test in both crates green while callers
    /// were told those names do not exist.
    #[test]
    fn the_published_catalogs_cover_every_instruction_core_has() {
        assert_covers!(Query, field_catalog().fields);

        let writes = writes_catalog();
        assert_covers!(Command, writes.commands);
        assert_covers!(Register, writes.metadata);
        assert_covers!(Setting, writes.settings);
    }

    /// The catalogs are worth publishing at all, which a vacuous
    /// `0 == ALL.len()` would not notice.
    #[test]
    fn the_published_catalogs_are_not_empty() {
        assert!(field_catalog().fields.len() > 20);
        let writes = writes_catalog();
        assert_eq!(writes.commands.len(), 4, "start, stop, pause and reboot");
        assert!(!writes.metadata.is_empty());
        assert!(!writes.settings.is_empty());
    }

    /// A caller reading `GET /v1/writes` has to be able to tell which list to
    /// write a name through, and the two write routes refuse each other's names
    /// — `sismatic_intent_relay::translate` turns a register submitted as a
    /// setting into a failure rather than a write with no recording freeze. Two
    /// lists that shared a name would advertise a choice that does not exist.
    #[test]
    fn no_name_is_published_as_both_a_register_and_a_setting() {
        let writes = writes_catalog();
        for register in &writes.metadata {
            assert!(
                Setting::from_str(&register.name).is_err(),
                "'{}' is published under both metadata and settings",
                register.name,
            );
        }
    }
}

#[cfg(all(test, unix))]
mod socket_file_tests {
    use super::SocketFile;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;

    // A fresh directory per test: socket paths have a short length limit, so
    // these stay under the system temp dir rather than the target dir.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sis-sock-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir.join("s.sock")
    }

    #[test]
    fn binds_with_group_access_and_removes_the_file_on_drop() {
        let path = scratch("bind");
        let socket = SocketFile::bind(&path).expect("bind");
        let mode = std::fs::metadata(&path)
            .expect("socket exists")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o660);
        drop(socket);
        assert!(!path.exists(), "the socket file outlived the server");
    }

    #[test]
    fn a_stale_socket_is_replaced() {
        let path = scratch("stale");
        // A listener that is dropped without unlinking: what a crash leaves.
        drop(UnixListener::bind(&path).expect("stale bind"));
        assert!(path.exists());
        SocketFile::bind(&path).expect("a socket nobody answers on is cleared");
    }

    #[test]
    fn a_socket_in_use_is_refused() {
        let path = scratch("live");
        let _live = UnixListener::bind(&path).expect("live bind");
        let err = SocketFile::bind(&path).expect_err("must not take a live socket");
        assert_eq!(err.kind(), std::io::ErrorKind::AddrInUse);
        assert!(path.exists(), "the live socket must be left alone");
    }

    #[test]
    fn a_regular_file_is_refused_not_deleted() {
        let path = scratch("file");
        std::fs::write(&path, "not a socket").expect("write");
        let err = SocketFile::bind(&path).expect_err("must not replace a file");
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(
            std::fs::read_to_string(&path).expect("kept"),
            "not a socket"
        );
    }
    /// The commonest misconfiguration, a path over the kernel's length limit,
    /// names the setting, the path and the limit rather than only `SUN_LEN`.
    #[test]
    fn a_path_too_long_names_the_setting_and_the_limit() {
        let dir = scratch("long");
        let path = dir.with_file_name(format!("{}.sock", "x".repeat(120)));
        let err = SocketFile::bind(&path).expect_err("over the limit on every unix");
        let message = err.to_string();
        assert!(message.starts_with("http.socket "), "{message}");
        assert!(message.contains(&*path.to_string_lossy()), "{message}");
        assert!(message.contains("about 100 bytes"), "{message}");
    }
}
