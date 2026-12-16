//! A client of sismatic-server's HTTP API, over TCP or a Unix socket.
//!
//! This is the whole of how a front-end that is not the server reaches a
//! device: by asking the server, which answers reads from its store and queues
//! writes for its intent relay. The crate's kind, `client-library`, may depend
//! on the wire contract (`sismatic-api-types`) and nothing else in the
//! workspace, and the `unreachable` rule in the root `Cargo.toml` keeps every
//! path from here to `sismatic-core` closed — so nothing built on this can
//! dial a recorder, however it is changed later.
//!
//! What the client adds over plain HTTP is what makes the server's guarantees
//! usable:
//!
//! - **Idempotent writes.** Every write is sent with an `Idempotency-Key`, and
//!   every retry of it reuses the key, so a retried `start` cannot start a
//!   second recording. See [`Client`] for which failures are retried.
//! - **Outcomes, not acceptances.** A write answers `202` before any device is
//!   contacted; [`Client::wait`] follows it to `succeeded`, `failed` or
//!   `canceled`, and keeps the last two apart.
//! - **Typed errors.** [`ClientError::Api`] carries the server's
//!   [`ErrorCode`](sismatic_api_types::ErrorCode), its
//!   [`Rejection`](sismatic_api_types::Rejection) and its message.
//! - **One table of operations.** [`ops::OPERATIONS`] is what `sisctl` and its
//!   MCP mode are generated from.
//!
//! ```no_run
//! # async fn demo() -> Result<(), sismatic_client::ClientError> {
//! use sismatic_client::{Client, Host, Target, Wait};
//!
//! let client = Client::new(Host::parse("unix:///run/sismatic/sismatic.sock").unwrap())?;
//! let room = Target::group("room-5");
//! let submission = client.start_recording(&room, None).await?;
//! let records = client.wait(&submission, Wait::default()).await?;
//! # let _ = records;
//! # Ok(())
//! # }
//! ```

mod client;
mod error;
mod host;
pub mod ops;
mod target;
mod writes;

pub use client::{Client, Export, IDEMPOTENCY_KEY, OPENAPI_PATH, Options};
pub use error::ClientError;
pub use host::{DEFAULT_HOST, Host, HostError};
pub use target::{PerTarget, Target};
pub use writes::{Submission, Wait, settled};

/// The wire contract, re-exported so a front-end names one crate.
pub use sismatic_api_types as api;
