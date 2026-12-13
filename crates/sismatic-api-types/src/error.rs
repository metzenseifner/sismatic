//! The error envelope and service health, shared by server and client so both
//! agree on the failure shape.

use serde::{Deserialize, Serialize};

use crate::write::Rejection;

/// A machine-readable classification of a failed request, letting a client
/// branch on the *kind* of error without string-matching the message. Mirrors
/// the variants the current web backend maps onto status codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// No device or group has the requested id (HTTP 404).
    UnknownDevice,
    /// The instruction name is not in the catalog (HTTP 400).
    BadInstruction,
    /// The request was understood as a shape and refused as a value (HTTP 400):
    /// a duration that does not parse, a size with an unknown unit, a schedule
    /// naming a field that does not exist.
    ///
    /// Distinct from [`BadInstruction`](Self::BadInstruction), which is the one
    /// narrower case that predates it and stays as it is because clients branch
    /// on it: an unknown *name* in a URL. This one classifies a bad *value* in a
    /// body, and it arrived with `/v1/config`, where a single request carries
    /// half a dozen values that can each be wrong on their own terms.
    BadRequest,
    /// The device was reached but the exchange failed (HTTP 502).
    DeviceError,
    /// A generic not-found (e.g. no reads for the given span).
    NotFound,
    /// The request contradicts state the server cannot change on its behalf
    /// (HTTP 409) — most often a metadata write during a recording, and
    /// otherwise a `PATCH /v1/config` naming a setting that is fixed until the
    /// process restarts.
    ///
    /// One code for all four [`Rejection`]s rather than one each, because they
    /// share a status and differ only in which precondition refused. *Which*
    /// one is carried by [`ApiError::rejection`] as a typed field beside this
    /// code — see that struct for why the two are separate fields. A config
    /// refusal carries no rejection: the four are admission rules of the write
    /// path, and "this cannot change while the process runs" is not one of them.
    Conflict,
    /// The server's config file states a `schema_version` this build does not
    /// read, or none at all (HTTP 409). Only `POST /v1/config/reload` answers
    /// with it: the request was fine, and the file on disk is at another
    /// layout. Change the file's `schema_version` (and its layout) to the one
    /// the message names, then reload again.
    ///
    /// A code of its own rather than [`Conflict`](Self::Conflict), which a
    /// reload also answers with, because the two are fixed differently: that
    /// one needs a restart, this one an edit to the file.
    UnsupportedSchemaVersion,
    /// An unexpected server-side failure (HTTP 500).
    Internal,
}

/// The body every failed request returns: a human `error` message, plus an
/// optional machine `code`. Serializes as `{ "error": "..." }` when `code` is
/// absent, staying compatible with the current backend's error shape.
///
/// # Why there is a second machine-readable field
///
/// [`code`](ApiError::code) classifies the *kind* of failure, and each kind has
/// its own status: `unknown_device` is a 404, `bad_instruction` a 400,
/// `device_error` a 502. [`rejection`](ApiError::rejection) says which
/// precondition refused a write, and every one of those is a 409. They are two
/// axes, and folding the second into `ErrorCode` would have made that enum a
/// union of two taxonomies — four of its variants sharing one status, with
/// nothing in the type to say which combine with which. It would also grow the
/// envelope enum every client shares each time an admission rule is added.
///
/// A fixed core plus typed optional members is the ordinary shape for this;
/// it is what RFC 7807 problem-details calls an extension member. Both optional
/// fields are skipped when absent, so an error that has neither serializes
/// exactly as it always did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ApiError {
    pub error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<ErrorCode>,
    /// Which precondition refused a write. Present only alongside
    /// [`ErrorCode::Conflict`], and the reason a client can tell "your metadata
    /// edit was discarded" from "the device is already doing what you asked" —
    /// which call for very different handling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejection: Option<Rejection>,
}

impl ApiError {
    /// A message-only error (no machine code), matching the legacy shape.
    pub fn message(msg: impl Into<String>) -> Self {
        Self {
            error: msg.into(),
            code: None,
            rejection: None,
        }
    }

    /// A classified error carrying both a message and a machine code.
    pub fn coded(code: ErrorCode, msg: impl Into<String>) -> Self {
        Self {
            error: msg.into(),
            code: Some(code),
            rejection: None,
        }
    }

    /// A refused write: [`ErrorCode::Conflict`] plus the precondition that
    /// refused it.
    ///
    /// The code is not a parameter. Every rejection is a conflict, and letting
    /// a caller pair a rejection with some other code is the one way these two
    /// fields could come to disagree.
    pub fn rejected(rejection: Rejection, msg: impl Into<String>) -> Self {
        Self {
            error: msg.into(),
            code: Some(ErrorCode::Conflict),
            rejection: Some(rejection),
        }
    }
}

/// Liveness of the read-side service, returned by `GET /health`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum ServiceStatus {
    Ok,
    Degraded,
}

/// The `GET /health` body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Health {
    pub status: ServiceStatus,
}
