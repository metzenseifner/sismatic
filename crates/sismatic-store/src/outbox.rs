use std::sync::Arc;
use std::time::Duration;

use sismatic_api_types::{
    Acceptance, Barrier, BatchId, DesiredRecordingState, DeviceDesiredRecordingState, DeviceId,
    GroupId, Intent, ReadValue, RecordingState, Rejection, Timestamp, WriteId, WriteRecord,
};

use crate::{ReadError, WriteError};

pub type DynWriteSubmit = Arc<dyn WriteSubmit>;
pub type DynWriteLog = Arc<dyn WriteLog>;
pub type DynWriteDrain = Arc<dyn WriteDrain>;
pub type DynReconcile = Arc<dyn Reconcile>;

/// Everything one submission carries, grouped because the values are only
/// meaningful together and an adapter needs all of them inside one critical
/// section. Passing them as arguments would let a caller reorder the `String`s
/// silently.
///
/// `targets` is a list rather than a single id because a group-addressed
/// request is admitted across every member *at once*. A device-addressed
/// request is the one-element case, so there is one code path and no branch on
/// "is this a group" inside the critical section — which matters, because that
/// branch would be the place a group's atomicity quietly stopped holding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submission {
    /// One id per target, in the same order, minted by the caller so a retry
    /// can carry the same ids. An adapter must reject a length mismatch rather
    /// than zipping the shorter of the two.
    pub ids: Vec<WriteId>,
    pub targets: Vec<DeviceId>,
    /// The group this request was addressed to, when it was addressed to one.
    ///
    /// Carried alongside the expanded `targets` rather than in place of them,
    /// because the two are needed for different things: the members are what
    /// admission is decided against, and the group is what the *expectation* is
    /// filed under (see [`group`](crate::group)). Recording it here rather than
    /// through a second call is what makes the expectation atomic with the
    /// admission it describes — a submission the table refuses must leave no
    /// trace, including no claim about what the device group was going to be.
    ///
    /// `None` for a device-addressed request. A device is not a device group,
    /// and a single device's own desired recording state already says what it
    /// was told.
    pub group: Option<GroupId>,
    /// `Some` when the members must act together — a rendezvous is armed and no
    /// row is dispatched until every one is ready. `None` for a single device,
    /// and for a group write that gains nothing from acting in unison.
    pub batch: Option<BatchId>,
    /// What to do if the rendezvous does not fill in time. Read only when
    /// `batch` is `Some`.
    pub barrier: Option<BarrierPolicy>,
    pub intent: Intent,
    pub at: Timestamp,
    /// When present, a repeat submission with the same `(device, key)` returns
    /// the original write instead of appending a second one.
    pub idempotency_key: Option<String>,
}

/// The barrier, as the outbox needs it: a policy and the bound it applies at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarrierPolicy {
    pub timeout: Duration,
    pub on_timeout: Barrier,
}

/// Why a submission did not become a queued write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmitError {
    /// The admission table refused it.
    ///
    /// Carries the state that refused *and* the device whose state it was: a
    /// group submission is admitted across every member, so "already
    /// recording" is not actionable without knowing which member said it.
    Rejected {
        device: DeviceId,
        rejection: Rejection,
        desired_recording_state: DesiredRecordingState,
    },
    /// The caller handed a `Submission` that does not describe anything: no
    /// targets, or a different number of ids than targets. A programming error
    /// rather than a storage failure, kept distinct so it cannot be read as a
    /// transient backend problem and retried.
    Malformed(String),
    /// The storage backend failed.
    Backend(String),
}

/// Appending intent. The only write capability the HTTP layer is given.
#[async_trait::async_trait]
pub trait WriteSubmit: Send + Sync {
    /// Admit `submission` against the device's current desired recording state
    /// and, if admitted, append it to that device's queue.
    ///
    /// **Atomicity is part of this contract**, and for a group it is atomicity
    /// across *every* target. The admission decision and the append are one
    /// unit: an implementation that reads one member's desired state, releases
    /// its lock, and then appends does not satisfy this trait, and neither
    /// does one that admits member A, finds member B refuses, and leaves A's
    /// row behind. A refused submission records nothing at all.
    ///
    /// When [`Submission::group`] is set, "records nothing at all" includes the
    /// group expectation [`expects`](crate::group::expects) derives from the
    /// intent: it is written inside the same unit, so a group that was refused
    /// never claims to have been asked for something.
    async fn submit(&self, submission: Submission) -> Result<Acceptance, SubmitError>;
}

/// Reading what was submitted. Absence is never an error, matching
/// [`ReadStore`](crate::ReadStore).
#[async_trait::async_trait]
pub trait WriteLog: Send + Sync {
    async fn write(&self, id: WriteId) -> Result<Option<WriteRecord>, ReadError>;

    /// Every write recorded for `device`, newest first.
    async fn writes_for(&self, device: DeviceId) -> Result<Vec<WriteRecord>, ReadError>;

    /// The device's desired recording state and epoch. An unknown device
    /// reports `DesiredRecordingState::Idle` at epoch 0, for the same reason
    /// `latest` reports `None`: this port holds what was submitted and no
    /// catalog of what exists.
    async fn desired_recording_state(
        &self,
        device: DeviceId,
    ) -> Result<DeviceDesiredRecordingState, ReadError>;
}

/// Fold the device's observed state into the device's desired recording state
/// to avoid the residual race (an operator started a recording from the front panel)
///
/// without this, the device's desired state would be "Idle" while the device is
/// actually recording.
pub const fn reconcile(
    desired_recording_state: DesiredRecordingState,
    observed: RecordingState,
) -> DesiredRecordingState {
    use DesiredRecordingState::{Idle, Paused, Recording};

    // Principle: the device is the source of truth: every reported state overrides the
    // desired one, and only `Unknown` leaves it alone, because a garbled reply proves nothing.
    match (desired_recording_state, observed) {
        (p, RecordingState::Unknown) => p,
        (_, RecordingState::Stopped) => Idle,
        (_, RecordingState::Started) => Recording,
        (_, RecordingState::Paused) => Paused,
    }
}

/// A device's move generation when a read was sent.
///
/// The generation counts the events that make a device's answer about its
/// recording state stale: the admission of a write that moves the recording
/// (see [`moves_recording`]) and the settling of one. It is a counter rather
/// than a timestamp so that two events inside one clock tick still differ, and
/// so that nothing depends on the observer's clock agreeing with the outbox's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FencingToken(pub u64);

/// What [`Reconcile::reconcile`] did with an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reconciled {
    /// Folded into the desired recording state (possibly changing nothing).
    Applied,
    /// Dropped: the read may predate a write this process admitted.
    Stale,
}

/// Whether an answer read under `token` may be folded in now.
///
/// Both conditions are needed. An unchanged generation alone would accept a
/// read sent while a start sat in the queue, which truthfully says `Stopped`
/// because the start has not run yet; nothing outstanding alone would accept a
/// read sent just before a start that has since run and settled.
pub const fn fresh(token: FencingToken, generation: u64, outstanding_moves: bool) -> bool {
    token.0 == generation && !outstanding_moves
}

/// Whether a write of this verb moves the recording, and so makes any answer
/// about it read before the write settled stale.
///
/// A reboot is not one: it is refused while recording, so it never moves the
/// recording state. Metadata and settings leave it where it is by definition.
pub const fn moves_recording(verb: Verb) -> bool {
    // Principle: total, wildcard-free match (algebraic data types): a new `Verb` fails to
    // compile here until someone decides whether it moves the recording.
    match verb {
        Verb::Start | Verb::Stop | Verb::Pause => true,
        Verb::Reboot | Verb::WriteMetadata | Verb::WriteSetting => false,
    }
}

/// What was claimed and what became of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Succeeded(ReadValue),
    /// Retryable if `attempts < max_attempts`; the adapter decides.
    Failed(String),
}

/// What a claim yielded.
///
/// Two cases rather than always a `Vec`, because the caller does genuinely
/// different things with them: a lone write goes to `Device::run`, a batch
/// goes to `DeviceGroup::run` so the members act in unison. Collapsing them
/// into a one-element list would put the "is this really a group" branch back
/// in the relay, decided by a length rather than by the outbox that armed the
/// rendezvous.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Claim {
    /// One write for the device that asked. The ordinary path.
    One(WriteRecord),
    /// A whole batch, handed to the member whose arrival completed the barrier
    /// (or whose tick found it timed out under [`Barrier::DispatchReady`]).
    ///
    /// Exactly one member's task ever receives this for a given batch — the
    /// others find their row already claimed and move on — so the group run
    /// happens once, from one task, and the members go out together.
    Batch {
        id: BatchId,
        /// One record per member being dispatched, ordered by device id.
        ///
        /// Sorted rather than in the group's configured order, because the
        /// barrier tracks membership as a set. Nothing downstream depends on
        /// the order — `DeviceGroup::run` spawns every member's exchange before
        /// awaiting any, so the members act in unison regardless — and a stable
        /// order makes a batch's records comparable between runs.
        ///
        /// Under `DispatchReady` after a timeout this is a *subset* of the
        /// batch: the members that never arrived are not included.
        records: Vec<WriteRecord>,
    },
}

/// Draining the queue. Held only by `sismatic-intent-relay`.
#[async_trait::async_trait]
pub trait WriteDrain: Send + Sync {
    /// Take the oldest claimable write for `device`, mark it `InFlight`, and
    /// return it.
    ///
    /// FIFO order per device is part of this contract: a metadata write
    /// submitted before a start must be claimed before it.
    ///
    /// A batched row at the head of a device's queue is *not* claimable until
    /// every sibling has reached the head of its own queue. Until then this
    /// answers `None` — and it must leave that row where it is rather than
    /// setting it aside, because the write behind it would otherwise
    /// overtake, which is the exact reordering per-device FIFO exists to
    /// prevent. When the last member arrives, that member's call returns
    /// [`Claim::Batch`] carrying every row.
    async fn claim_next(
        &self,
        device: DeviceId,
        at: Timestamp,
    ) -> Result<Option<Claim>, WriteError>;

    /// Record what happened. A `Failed` outcome on a write whose recorded
    /// transition moved the desired recording state rolls that state back, so
    /// a start that never reached the device does not freeze metadata forever.
    async fn settle(&self, id: WriteId, outcome: Outcome, at: Timestamp) -> Result<(), WriteError>;

    /// Writes left `InFlight` by a previous process. Returned so the relay
    /// can decide per write whether to replay; see the recovery section.
    async fn in_flight(&self, device: DeviceId) -> Result<Vec<WriteRecord>, WriteError>;
}

/// Folding what a device reported into its desired recording state. Held by
/// `sismatic-sync`, whose `RUNNING_STATE` poll reports on a timer, and by
/// `sismatic-intent-relay`, which re-reads the device before a metadata write,
/// before a reboot, and when it recovers writes a previous process left in
/// flight.
///
/// A port of its own rather than more methods on [`WriteDrain`], because the
/// two have different holders. The poll loop needs these two verbs; on
/// `WriteDrain` it would also be handed `claim_next` and `settle`, and nothing
/// but review would stop it from dispatching a write. Split, a poll loop cannot
/// name the queue at all.
///
/// The call is an Event Message (Hohpe & Woolf): the device is a second source
/// of commands, through its front panel, and this is how such a command reaches
/// the admission table. When the device and the outbox disagree, the device
/// wins, except when it reports nothing; see [`reconcile`] for the table.
///
/// # Two calls, a fencing token between them
///
/// "The device wins" holds only for an answer that describes the device *after*
/// everything this process asked of it. A `RUNNING_STATE` read sent before a
/// start reached the device answers `Stopped`, and so does a read sent after
/// the start was admitted but before the relay ran it. Either answer, folded in,
/// would move an admitted `Recording` back to `Idle` and unfreeze metadata for
/// a take about to begin — a metadata edit admitted in that window then reaches
/// a recorder mid-take.
///
/// So the observer takes a [`fencing_token`](Self::fencing_token) *before* it sends the read
/// and hands it back with the answer; the adapter folds the answer in only when
/// [`fresh`] says no recording-moving write was admitted or settled in between,
/// and none is still owed. A stale answer is dropped, not queued: the next poll
/// is an answer that is not.
#[async_trait::async_trait]
pub trait Reconcile: Send + Sync {
    /// Where `device`'s recording-moving writes stand now. Taken before the
    /// read whose answer will be passed to [`reconcile`](Self::reconcile).
    async fn fencing_token(&self, device: DeviceId) -> Result<FencingToken, WriteError>;

    /// Fold `observed` into `device`'s desired recording state, advancing the
    /// epoch when the observation opens a recording this process never admitted
    /// — unless `token` shows the read may predate a write of this process's
    /// own, in which case nothing changes and [`Reconciled::Stale`] says so.
    async fn reconcile(
        &self,
        device: DeviceId,
        token: FencingToken,
        observed: RecordingState,
    ) -> Result<Reconciled, WriteError>;
}

/// An [`Intent`] with its payload stripped. The admission table depends on the
/// verb alone, and a `Copy` argument is what lets that table be a `const fn`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Start,
    Stop,
    Pause,
    Reboot,
    WriteMetadata,
    WriteSetting,
}

impl Verb {
    /// Total and wildcard-free: a new [`Intent`] variant stops this compiling
    /// until it has been classified.
    pub fn of(intent: &Intent) -> Self {
        // Principle: total, wildcard-free match (algebraic data types): a new `Intent`
        // variant fails to compile here until someone classifies it.
        match intent {
            Intent::StartRecording => Verb::Start,
            Intent::StopRecording => Verb::Stop,
            Intent::PauseRecording => Verb::Pause,
            Intent::Reboot => Verb::Reboot,
            Intent::SetMetadata { .. } => Verb::WriteMetadata,
            Intent::SetSetting { .. } => Verb::WriteSetting,
        }
    }
}

/// The admission decision, as one total function over `DesiredRecordingState × Verb`.
///
/// Eighteen cases, all written out, so the policy reads as a table rather than
/// being inferred from control flow — and is testable without a device, a
/// store, a clock, or a task.
///
/// `Ok(state)` is the state the device is now *intended* to be in. A verb that
/// does not move the recording returns the state it was given.
pub const fn admit(
    desired_recording_state: DesiredRecordingState,
    verb: Verb,
) -> Result<DesiredRecordingState, Rejection> {
    use DesiredRecordingState::{Idle, Paused, Recording};

    // Principle: decision table (Parnas): 3 states times 6 verbs, all 18 rows written out,
    // so the policy is read off the match rather than inferred from control flow.
    match (desired_recording_state, verb) {
        (Idle, Verb::Start) => Ok(Recording),
        (Idle, Verb::Stop) => Err(Rejection::NotRecording),
        (Idle, Verb::Pause) => Err(Rejection::NotRecording),
        (Idle, Verb::Reboot) => Ok(Idle),
        (Idle, Verb::WriteMetadata) => Ok(Idle),
        (Idle, Verb::WriteSetting) => Ok(Idle),

        (Recording, Verb::Start) => Err(Rejection::AlreadyRecording),
        (Recording, Verb::Stop) => Ok(Idle),
        (Recording, Verb::Pause) => Ok(Paused),
        // A reboot would end the take in progress, and nothing can bring it
        // back. Refused rather than admitted-and-ending: the cost of refusing
        // is one stop first, the cost of admitting is a truncated lecture.
        (Recording, Verb::Reboot) => Err(Rejection::RecordingInProgress),
        (Recording, Verb::WriteMetadata) => Err(Rejection::MetadataFrozen),
        (Recording, Verb::WriteSetting) => Ok(Recording),

        // A paused recording is still a recording: `RecordingState::is_recording`
        // in core returns true for `Paused`, and the metadata of the take in
        // progress is no more writable than it was a moment ago.
        (Paused, Verb::Start) => Ok(Recording),
        (Paused, Verb::Stop) => Ok(Idle),
        (Paused, Verb::Pause) => Err(Rejection::AlreadyPaused),
        (Paused, Verb::Reboot) => Err(Rejection::RecordingInProgress),
        (Paused, Verb::WriteMetadata) => Err(Rejection::MetadataFrozen),
        (Paused, Verb::WriteSetting) => Ok(Paused),
    }
}

/// Whether this transition begins a new recording, which is the event that
/// seals the previous recording's metadata.
///
/// `Paused -> Recording` is a *resume* and does not open a new take, so it does
/// not advance the counter.
pub const fn opens_recording(before: DesiredRecordingState, after: DesiredRecordingState) -> bool {
    use DesiredRecordingState::{Idle, Recording};

    matches!((before, after), (Idle, Recording))
}

/// Undo the change a verb made to the desired recording state, for a write
/// that failed terminally.
///
/// Conservative by construction: it only moves back along the three transitions
/// a failure can invalidate, and leaves every other state alone. The point is
/// that a start which never reached the device must stop freezing metadata —
/// without this, one unreachable recorder makes its own metadata permanently
/// unwritable. Anything this gets wrong is corrected by the next [`reconcile`]
/// against a state the device actually reported.
///
/// Not the inverse of [`admit`], and cannot be: `admit` maps two states onto
/// `Recording` (a start from idle and a resume from paused), so the state alone
/// does not say which one to undo. Rolling `Recording` back to `Idle` for a
/// `Start` is right for the first and wrong for the second, and it is the safe
/// direction of wrong — it unfreezes metadata that a failed write should not
/// have frozen, rather than freezing metadata nothing is recording.
pub const fn rollback(
    desired_recording_state: DesiredRecordingState,
    verb: Verb,
) -> DesiredRecordingState {
    use DesiredRecordingState::{Idle, Paused, Recording};

    // Think: undo only the three rows where `admit` moved the state; the last row is the
    // identity, so a failed metadata write never unfreezes a recording.
    match (desired_recording_state, verb) {
        (Recording, Verb::Start) => Idle,
        (Idle, Verb::Stop) => Recording,
        (Paused, Verb::Pause) => Recording,
        (other, _) => other,
    }
}

/// Whether a write that failed may be attempted again.
///
/// The adapter's retry arm consults this before spending another unit of the
/// retry budget, so the policy lives here beside [`admit`] and [`rollback`]
/// rather than in each adapter.
///
/// Every verb is retryable but one. A failed reboot is the case the retry arm
/// gets backwards: the device drops the session as it restarts, so the
/// acknowledgement losing the race against the teardown is the *expected* way
/// for a reboot that worked to report failure. Retrying it would reboot the
/// device a second time, and once more each time the budget allows. A failure
/// is therefore terminal, and reported, for an operator to judge.
///
/// Wildcard-free, so a new [`Verb`] stops this compiling until someone has
/// decided whether sending it twice is safe.
pub const fn retryable(verb: Verb) -> bool {
    // Principle: total, wildcard-free match (algebraic data types): a new `Verb` fails to
    // compile here until someone decides whether sending it twice is safe.
    match verb {
        Verb::Start | Verb::Stop | Verb::Pause | Verb::WriteMetadata | Verb::WriteSetting => true,
        Verb::Reboot => false,
    }
}

/// The epoch a write admitted from `before` into `after` belongs to.
///
/// A metadata write admitted while idle is preparing the *next* recording, so
/// it is stamped `epoch + 1` — the same number the `Start` that follows it
/// will carry. That is what makes "these fields belong to that take" a
/// checkable statement rather than an assumption about ordering.
pub const fn epoch_of(
    before: DesiredRecordingState,
    after: DesiredRecordingState,
    epoch: u64,
) -> u64 {
    // Think: the epoch counts takes, and anything admitted from `Idle` prepares the next
    // take, so it carries `epoch + 1` whatever `after` is.
    match (before, after) {
        (DesiredRecordingState::Idle, _) => epoch + 1,
        _ => epoch,
    }
}

#[test]
fn the_admission_policy_is_a_table() {
    use DesiredRecordingState::*;
    use Rejection::*;
    use Verb::*;

    assert_eq!(admit(Idle, Start), Ok(Recording));
    assert_eq!(admit(Idle, Stop), Err(NotRecording));
    assert_eq!(admit(Idle, Pause), Err(NotRecording));
    assert_eq!(admit(Idle, Reboot), Ok(Idle));
    assert_eq!(admit(Idle, WriteMetadata), Ok(Idle));
    assert_eq!(admit(Idle, WriteSetting), Ok(Idle));
    assert_eq!(admit(Recording, Start), Err(AlreadyRecording));
    assert_eq!(admit(Recording, Stop), Ok(Idle));
    assert_eq!(admit(Recording, Pause), Ok(Paused));
    assert_eq!(admit(Recording, Reboot), Err(RecordingInProgress));
    assert_eq!(admit(Recording, WriteMetadata), Err(MetadataFrozen));
    assert_eq!(admit(Recording, WriteSetting), Ok(Recording));
    assert_eq!(admit(Paused, Start), Ok(Recording));
    assert_eq!(admit(Paused, Stop), Ok(Idle));
    assert_eq!(admit(Paused, Pause), Err(AlreadyPaused));
    assert_eq!(admit(Paused, Reboot), Err(RecordingInProgress));
    assert_eq!(admit(Paused, WriteMetadata), Err(MetadataFrozen));
    assert_eq!(admit(Paused, WriteSetting), Ok(Paused));
}

/// The requirement, stated once against the whole domain rather than per case.
#[test]
fn metadata_is_writable_exactly_when_no_recording_is_in_progress() {
    for desired_recording_state in [
        DesiredRecordingState::Idle,
        DesiredRecordingState::Recording,
        DesiredRecordingState::Paused,
    ] {
        assert_eq!(
            admit(desired_recording_state, Verb::WriteMetadata).is_ok(),
            desired_recording_state == DesiredRecordingState::Idle,
            "metadata admissibility disagreed with the desired state at \
             {desired_recording_state:?}"
        );
    }
}

/// The failure this exists to prevent: a start that never reached the device
/// leaving that device's metadata frozen for the life of the process.
#[test]
fn a_failed_start_stops_freezing_metadata() {
    let after_failure = rollback(DesiredRecordingState::Recording, Verb::Start);
    assert_eq!(after_failure, DesiredRecordingState::Idle);
    assert_eq!(
        admit(after_failure, Verb::WriteMetadata),
        Ok(DesiredRecordingState::Idle)
    );
}

/// A write never moved the desired recording state, so a failed one has
/// nothing to undo. Stated because the tempting simplification — roll back
/// whenever anything fails — would unfreeze a live recording on a failed
/// metadata write.
#[test]
fn rolling_back_a_verb_that_moves_nothing_is_the_identity() {
    for desired_recording_state in [
        DesiredRecordingState::Idle,
        DesiredRecordingState::Recording,
        DesiredRecordingState::Paused,
    ] {
        for verb in [Verb::Reboot, Verb::WriteMetadata, Verb::WriteSetting] {
            assert_eq!(
                rollback(desired_recording_state, verb),
                desired_recording_state
            );
        }
    }
}

/// `rollback` undoes only the transition the verb could have caused. A stop
/// that fails while the desired state is already `Paused` was not the thing
/// that put it there, so it is left alone for [`reconcile`] to settle.
#[test]
fn rollback_leaves_a_desired_state_the_verb_did_not_produce() {
    assert_eq!(
        rollback(DesiredRecordingState::Paused, Verb::Stop),
        DesiredRecordingState::Paused
    );
    assert_eq!(
        rollback(DesiredRecordingState::Idle, Verb::Start),
        DesiredRecordingState::Idle
    );
    assert_eq!(
        rollback(DesiredRecordingState::Recording, Verb::Pause),
        DesiredRecordingState::Recording
    );
}

/// The requirement, stated once against the whole domain: a reboot is admitted
/// exactly when no recording is in progress, so a take is never ended by one.
#[test]
fn a_reboot_is_admitted_exactly_when_no_recording_is_in_progress() {
    for desired_recording_state in [
        DesiredRecordingState::Idle,
        DesiredRecordingState::Recording,
        DesiredRecordingState::Paused,
    ] {
        assert_eq!(
            admit(desired_recording_state, Verb::Reboot).is_ok(),
            desired_recording_state == DesiredRecordingState::Idle,
            "reboot admissibility disagreed with the desired state at \
             {desired_recording_state:?}"
        );
    }
}

/// Only the reboot is excluded from retries; every other verb keeps the
/// budget it had.
#[test]
fn only_a_reboot_is_never_retried() {
    use Verb::*;
    for verb in [Start, Stop, Pause, Reboot, WriteMetadata, WriteSetting] {
        assert_eq!(retryable(verb), verb != Reboot, "{verb:?}");
    }
}

/// An idle reboot is stamped with the next epoch, as an idle metadata write
/// is. It looks like a bug and is not: the epoch counts takes, a reboot opens
/// none, and the next start carries the same number.
#[test]
fn an_idle_reboot_carries_the_next_epoch_without_opening_a_take() {
    let after = admit(DesiredRecordingState::Idle, Verb::Reboot).unwrap();
    assert!(!opens_recording(DesiredRecordingState::Idle, after));
    assert_eq!(epoch_of(DesiredRecordingState::Idle, after, 4), 5);
}

/// The device is the authority on every disagreement but one.
#[test]
fn reconcile_lets_the_device_win_except_when_it_says_nothing() {
    for desired_recording_state in [
        DesiredRecordingState::Idle,
        DesiredRecordingState::Recording,
        DesiredRecordingState::Paused,
    ] {
        assert_eq!(
            reconcile(desired_recording_state, RecordingState::Stopped),
            DesiredRecordingState::Idle
        );
        assert_eq!(
            reconcile(desired_recording_state, RecordingState::Started),
            DesiredRecordingState::Recording
        );
        assert_eq!(
            reconcile(desired_recording_state, RecordingState::Paused),
            DesiredRecordingState::Paused
        );
        // A garbled reply is not evidence of anything. Reading `Unknown` as
        // `Stopped` would unfreeze metadata mid-recording, which is the one
        // outcome the freeze exists to prevent.
        assert_eq!(
            reconcile(desired_recording_state, RecordingState::Unknown),
            desired_recording_state
        );
    }
}

/// An answer counts only when nothing of this process's own moved, or could
/// still move, the recording while the read was out.
#[test]
fn an_answer_is_fresh_only_with_no_move_in_between_and_none_owed() {
    let token = FencingToken(3);
    assert!(fresh(token, 3, false));
    // A start admitted (or settled) after the read was sent.
    assert!(!fresh(token, 4, false));
    // A start still queued: the device truthfully says `Stopped`, for now.
    assert!(!fresh(token, 3, true));
    assert!(!fresh(token, 4, true));
}

#[test]
fn only_the_lifecycle_verbs_move_the_recording() {
    use Verb::*;
    for verb in [Start, Stop, Pause, Reboot, WriteMetadata, WriteSetting] {
        assert_eq!(
            moves_recording(verb),
            matches!(verb, Start | Stop | Pause),
            "{verb:?}"
        );
    }
}

/// Only a take that *begins* seals the previous one's metadata, so a resume
/// must not advance the counter — otherwise pausing and resuming would strand
/// the metadata written for the take still running.
#[test]
fn the_epoch_advances_on_a_start_and_not_on_a_resume() {
    assert!(opens_recording(
        DesiredRecordingState::Idle,
        DesiredRecordingState::Recording
    ));
    assert!(!opens_recording(
        DesiredRecordingState::Paused,
        DesiredRecordingState::Recording
    ));

    // A metadata write admitted while idle is stamped with the epoch of the
    // recording it is preparing — the same one the start that follows carries.
    assert_eq!(
        epoch_of(DesiredRecordingState::Idle, DesiredRecordingState::Idle, 4),
        5
    );
    assert_eq!(
        epoch_of(
            DesiredRecordingState::Idle,
            DesiredRecordingState::Recording,
            4
        ),
        5
    );
    // Nothing admitted during a take can belong to a different one.
    assert_eq!(
        epoch_of(
            DesiredRecordingState::Recording,
            DesiredRecordingState::Recording,
            5
        ),
        5
    );
    assert_eq!(
        epoch_of(
            DesiredRecordingState::Paused,
            DesiredRecordingState::Recording,
            5
        ),
        5
    );
}
