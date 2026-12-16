//! What can go wrong, as one type with a variant per thing a caller acts on
//! differently.
//!
//! The server already classifies its refusals: every error body is an
//! [`ApiError`] with an [`ErrorCode`] and, for a write refused by an admission
//! rule, a [`Rejection`]. [`ClientError::Api`] keeps all three, and the
//! server's message verbatim, because that message is written to be acted on:
//! a group id sent to a device route comes back naming the route that would
//! have worked.
//!
//! The write outcomes are variants of their own because a `202` is not a
//! result. [`WriteFailed`](ClientError::WriteFailed) and
//! [`WriteCanceled`](ClientError::WriteCanceled) stay apart for the reason
//! the server's `WriteStatus` gives: one says retry or chase the recorder, the
//! other says the recorder is gone and a retry would only produce a `404`.

use std::fmt;

use sismatic_api_types::{ApiError, ErrorCode, Rejection, WriteRecord, WriteStatus};

/// Every failure a [`Client`](crate::Client) call can report.
#[derive(Debug)]
pub enum ClientError {
    /// The server answered with an error status.
    Api {
        status: u16,
        code: Option<ErrorCode>,
        rejection: Option<Rejection>,
        message: String,
    },
    /// No connection could be made: nothing is listening at the host, or it
    /// cannot be reached. The request was never sent.
    Unreachable { host: String, detail: String },
    /// The connection broke or timed out after the request may have been sent.
    Transport { host: String, detail: String },
    /// The server answered with a body this client cannot read: a version
    /// mismatch, or something that is not sismatic-server on that port.
    Decode { what: String, detail: String },
    /// A request this client would not send, e.g. a body that is not a JSON
    /// object.
    Invalid(String),
    /// At least one write of a submission failed for good. Every record of
    /// the submission is carried, so a caller can see which members succeeded.
    WriteFailed { records: Vec<WriteRecord> },
    /// At least one write was canceled because its device left the fleet, and
    /// none failed.
    WriteCanceled { records: Vec<WriteRecord> },
    /// The wait ran out before every write settled. The writes are still
    /// queued; their ids are in `records`, as last seen.
    WaitTimedOut { records: Vec<WriteRecord> },
}

impl ClientError {
    pub(crate) fn from_body(status: u16, body: &[u8]) -> Self {
        match serde_json::from_slice::<ApiError>(body) {
            Ok(api) => Self::Api {
                status,
                code: api.code,
                rejection: api.rejection,
                message: api.error,
            },
            Err(_) => Self::Api {
                status,
                code: None,
                rejection: None,
                message: {
                    let text = String::from_utf8_lossy(body);
                    let text = text.trim();
                    if text.is_empty() {
                        format!("the server answered {status} with no body")
                    } else {
                        text.chars().take(500).collect()
                    }
                },
            },
        }
    }

    /// The server's code, when the server answered with one.
    #[must_use]
    pub fn code(&self) -> Option<ErrorCode> {
        match self {
            Self::Api { code, .. } => *code,
            _ => None,
        }
    }

    /// Whether this is the server saying "no such device or group".
    #[must_use]
    pub fn is_not_found(&self) -> bool {
        matches!(
            self,
            Self::Api {
                code: Some(ErrorCode::UnknownDevice | ErrorCode::NotFound),
                ..
            } | Self::Api { status: 404, .. }
        )
    }

    /// The write records a write-outcome error carries.
    #[must_use]
    pub fn records(&self) -> &[WriteRecord] {
        match self {
            Self::WriteFailed { records }
            | Self::WriteCanceled { records }
            | Self::WaitTimedOut { records } => records,
            _ => &[],
        }
    }
}

fn reasons(records: &[WriteRecord], pick: fn(&WriteStatus) -> Option<&str>) -> String {
    records
        .iter()
        .filter_map(|r| pick(&r.status).map(|reason| format!("{} ({}): {reason}", r.device, r.id)))
        .collect::<Vec<_>>()
        .join("; ")
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Api {
                status,
                code,
                message,
                ..
            } => match code {
                Some(code) => {
                    let code = serde_json::to_value(code)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_owned))
                        .unwrap_or_default();
                    write!(f, "{message} ({status} {code})")
                }
                None => write!(f, "{message} ({status})"),
            },
            Self::Unreachable { host, detail } => write!(
                f,
                "cannot reach sismatic-server at {host}: {detail}. Is it running, and is \
                 --host / SISMATIC_HOST right?"
            ),
            Self::Transport { host, detail } => {
                write!(f, "the connection to {host} failed: {detail}")
            }
            Self::Decode { what, detail } => write!(
                f,
                "could not read the server's {what}: {detail}. Client and server versions \
                 may differ; compare `sisctl version`"
            ),
            Self::Invalid(msg) => f.write_str(msg),
            Self::WriteFailed { records } => write!(
                f,
                "write failed: {}",
                reasons(records, |s| match s {
                    WriteStatus::Failed { reason } => Some(reason),
                    _ => None,
                })
            ),
            Self::WriteCanceled { records } => write!(
                f,
                "write canceled: {}",
                reasons(records, |s| match s {
                    WriteStatus::Canceled { reason } => Some(reason),
                    _ => None,
                })
            ),
            Self::WaitTimedOut { records } => {
                let open: Vec<_> = records
                    .iter()
                    .filter(|r| matches!(r.status, WriteStatus::Pending | WriteStatus::InFlight))
                    .map(|r| format!("{} ({})", r.device, r.id))
                    .collect();
                write!(
                    f,
                    "timed out waiting for {}; the writes are still queued, follow them \
                     with `sisctl write wait <id>`",
                    open.join(", ")
                )
            }
        }
    }
}

impl std::error::Error for ClientError {}
