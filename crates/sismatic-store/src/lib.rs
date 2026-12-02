//! The storage ports: the seam the request side and the device side meet across.
//!
//! The store holds two models. The *observations* are what each device last
//! reported, field by field. The *intents* (the [`outbox`]) are what callers
//! asked devices to do, queued per device. The ports are split by model and by
//! capability, so each holder can name only the verbs it uses:
//!
//! | Model        | Port                                  | Held by                         |
//! |--------------|---------------------------------------|---------------------------------|
//! | observations | [`WriteStore`]                        | `sismatic-sync` (projection writer) |
//! | observations | [`ReadStore`]                         | `sismatic-http-api`             |
//! | observations | [`Lifecycle`]                         | the composition root's sweeper  |
//! | intents      | [`outbox::WriteSubmit`], [`outbox::WriteLog`], [`GroupState`] | `sismatic-http-api` |
//! | intents      | [`outbox::WriteDrain`]                | `sismatic-intent-relay`         |
//! | intents      | [`outbox::Reconcile`]                 | `sismatic-sync`, `sismatic-intent-relay` |
//!
//! Only the composition root knows which of these are one object. Neither the
//! request side nor the device side can name the other, which is what keeps
//! `sismatic-http-api` free of a compile path to the device model.
//!
//! `sismatic-sync` is the *projection writer*: it keeps the observations
//! current. It is not the CQRS write side, which is the outbox.
//!
//! [`Lifecycle`] says what stops being recorded. It is separate from
//! [`WriteStore`] because it is written by a different caller on a different
//! clock — a sweeper on a timer, not a poll loop on a device — and a
//! `WriteStore` that also pruned would hand every poll loop a method it must
//! never call. See [`lifecycle`] for the rest of the argument.
//!
//! # Why every method is keyed by `(device, field)`
//!
//! A [`Read`] is a statement about one *quantity* on one device — the value
//! of `SSH_PORT` on `atrium-101`, as of some instant — so "the latest read"
//! is only a well-formed question once a field is named. Keying on the device
//! alone would make the store hold one read per device, and since the sync
//! driver runs an independent poll loop per `(device, field)` pair (dozens of
//! them under a `'*'` wildcard schedule), each loop's write would evict the
//! last: `latest` would answer with whichever field happened to be polled most
//! recently, and no caller could ask for the field it actually wanted.
//!
//! The pair is therefore the store's primary key, and it is the projection
//! writer's grain as well — one poll loop, one key, no two loops contending for a slot.
//! [`latest_all`](ReadStore::latest_all) exists because "everything known about
//! this device" is a genuinely different question from a point read, and one an
//! adapter can answer far better than a caller looping over a field catalog it
//! would first have to obtain from somewhere.

use std::sync::Arc;

use sismatic_api_types::{DeviceId, FieldName, Read, TimeSpan};

pub mod catalog;
pub mod error;
pub mod group;
pub mod lifecycle;
pub mod outbox;
pub mod status;

pub use catalog::{DeviceCatalog, DynDeviceCatalog};
pub use error::{ReadError, WriteError};
pub use group::{DynGroupState, GroupState};
pub use lifecycle::{DynLifecycle, Lifecycle, Swept, Usage};
pub use status::{DeviceStatus, DynDeviceStatus};

/// A convenient object-safe handle.
pub type DynReadStore = Arc<dyn ReadStore>;
pub type DynWriteStore = Arc<dyn WriteStore>;

/// Reading persisted state. Absence is never an error — see [`error`].
#[async_trait::async_trait]
pub trait ReadStore: Send + Sync {
    /// The most recent read of `field` on `dev`, or `None` if this pair has
    /// never been recorded.
    ///
    /// `None` deliberately conflates "no such device", "no such field" and
    /// "known pair, never yet polled": the store records what the sync side
    /// wrote and holds no catalog of what *could* be written, so it cannot tell
    /// the three apart. A caller that must distinguish them needs the device
    /// registry or the instruction catalog, neither of which is this port's job.
    async fn latest(&self, dev: DeviceId, field: FieldName) -> Result<Option<Read>, ReadError>;

    /// The most recent read of *every* field recorded for `dev`, ordered by
    /// field name.
    ///
    /// Ordered so the rendered JSON is deterministic — stable diffs, stable
    /// snapshot tests — rather than reflecting an adapter's hash iteration
    /// order. An unknown device yields an empty vector, for the same reason
    /// [`latest`](Self::latest) yields `None`.
    async fn latest_all(&self, dev: DeviceId) -> Result<Vec<Read>, ReadError>;

    /// Every recorded read of `field` on `dev` whose timestamp falls in
    /// `span`, oldest first.
    ///
    /// The field is required rather than optional because a history is a series
    /// of one quantity: interleaving `SSH_PORT` and `RUNNING_STATE` into one
    /// time-ordered list produces a sequence no caller can plot and every caller
    /// would immediately re-partition by field.
    async fn between(
        &self,
        dev: DeviceId,
        field: FieldName,
        span: TimeSpan,
    ) -> Result<Vec<Read>, ReadError>;
}

/// Persisting what the poll loops read.
#[async_trait::async_trait]
pub trait WriteStore: Send + Sync {
    /// Record `read` as the current value of its `(device, field)` pair, and
    /// append it to that pair's history.
    ///
    /// The key is carried *inside* the read rather than passed alongside it,
    /// so a caller cannot file a read under a pair it does not belong to.
    async fn upsert_latest(&self, read: Read) -> Result<(), WriteError>;
}
