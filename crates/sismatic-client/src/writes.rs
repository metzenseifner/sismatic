//! Following a write from its `202` to its outcome.
//!
//! The server answers a write before any device is contacted: a `202` says the
//! intent was recorded, and `GET /v1/writes/{id}` says what became of it. A
//! [`Submission`] is that `202`, and [`Client::wait`] polls each of its writes
//! until all of them settle.
//!
//! "Settled" is the server's terminal states: `succeeded`, `failed`,
//! `canceled`. A wait that sees any `failed` reports
//! [`ClientError::WriteFailed`]; otherwise any `canceled` is
//! [`ClientError::WriteCanceled`]; otherwise it returns the records, each
//! carrying the device's echo. Running out of time is
//! [`ClientError::WaitTimedOut`], and it cancels nothing: the writes stay
//! queued, and their ids are in the error.

use std::time::Duration;

use serde::Serialize;
use sismatic_api_types::{Acceptance, WriteRecord, WriteStatus};

use crate::client::Client;
use crate::error::ClientError;
use crate::target::Target;

/// An accepted write request: what was addressed, the key it was sent under,
/// and the server's `202` body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Submission {
    #[serde(skip)]
    pub target: Target,
    /// Repeat this key to make a retry of the same request safe, including from
    /// another process: the server returns the original writes for it.
    pub idempotency_key: String,
    #[serde(flatten)]
    pub acceptance: Acceptance,
}

impl Submission {
    /// The ids of the writes this submission produced, one per target device.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.acceptance.writes.iter().map(|w| w.id.as_str())
    }
}

/// How long to wait, and how often to look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wait {
    pub timeout: Duration,
    /// The first pause between two polls; it grows by half each round, up to
    /// [`max_interval`](Self::max_interval).
    pub interval: Duration,
    pub max_interval: Duration,
}

impl Default for Wait {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(30),
            interval: Duration::from_millis(100),
            max_interval: Duration::from_secs(1),
        }
    }
}

impl Wait {
    /// [`Wait::default`] with another timeout.
    #[must_use]
    pub fn timeout(timeout: Duration) -> Self {
        Self {
            timeout,
            ..Self::default()
        }
    }
}

/// Whether a write has reached a state it will not leave.
#[must_use]
pub fn settled(record: &WriteRecord) -> bool {
    !matches!(record.status, WriteStatus::Pending | WriteStatus::InFlight)
}

impl Client {
    /// Poll `ids` until every one settles, or `wait.timeout` passes.
    ///
    /// `progress` is called after each round with the records as last seen,
    /// so a front-end can report how far a group write has got.
    ///
    /// # Errors
    ///
    /// The write outcomes in the module docs, or any error of
    /// [`Client::write`].
    pub async fn wait_ids(
        &self,
        ids: &[String],
        wait: Wait,
        mut progress: impl FnMut(&[WriteRecord]),
    ) -> Result<Vec<WriteRecord>, ClientError> {
        let deadline = tokio::time::Instant::now() + wait.timeout;
        let mut interval = wait.interval;
        let mut records: Vec<Option<WriteRecord>> = vec![None; ids.len()];
        loop {
            for (slot, id) in records.iter_mut().zip(ids) {
                if slot.as_ref().is_some_and(settled) {
                    continue;
                }
                *slot = Some(self.write(id).await?);
            }
            let seen: Vec<WriteRecord> = records.iter().flatten().cloned().collect();
            progress(&seen);
            if seen.len() == ids.len() && seen.iter().all(settled) {
                return outcome(seen);
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Err(ClientError::WaitTimedOut { records: seen });
            }
            tokio::time::sleep(interval.min(deadline - now)).await;
            interval = (interval * 3 / 2).min(wait.max_interval);
        }
    }

    /// [`wait_ids`](Self::wait_ids) over every write of `submission`.
    ///
    /// # Errors
    ///
    /// As [`wait_ids`](Self::wait_ids).
    pub async fn wait(
        &self,
        submission: &Submission,
        wait: Wait,
    ) -> Result<Vec<WriteRecord>, ClientError> {
        let ids: Vec<String> = submission.ids().map(str::to_owned).collect();
        self.wait_ids(&ids, wait, |_| {}).await
    }
}

/// Classify a fully settled set, failures first.
fn outcome(records: Vec<WriteRecord>) -> Result<Vec<WriteRecord>, ClientError> {
    if records
        .iter()
        .any(|r| matches!(r.status, WriteStatus::Failed { .. }))
    {
        return Err(ClientError::WriteFailed { records });
    }
    if records
        .iter()
        .any(|r| matches!(r.status, WriteStatus::Canceled { .. }))
    {
        return Err(ClientError::WriteCanceled { records });
    }
    Ok(records)
}
