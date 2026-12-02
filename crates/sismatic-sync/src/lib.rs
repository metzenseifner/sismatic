//! `sismatic-sync` — the projection writer.
//!
//! Polls each device on a schedule through `sismatic-core` and records what it
//! read through the store's `WriteStore` port, so the HTTP side can answer
//! questions about a device without dialing it. A `RUNNING_STATE` poll is also
//! reported through the `Reconcile` port, which folds it into the outbox.
//!
//! The mapping from a decoded device value onto its wire DTO lives in
//! `sismatic-translate`, which `sismatic-intent-relay` uses as well.

mod driver;

pub use driver::{FieldSchedule, SyncConfig, SyncHandle, fixed, fixed_fleet, spawn};
