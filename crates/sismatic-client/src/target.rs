//! What a call addresses: one device, or a group of them.
//!
//! The server keeps the two in separate route spaces (`/devices/{id}` and
//! `/groups/{id}`) and refuses an id sent to the wrong one, so the choice is
//! made here, explicitly, rather than by trying one and falling back to the
//! other. [`Client::resolve`](crate::Client::resolve) is the convenience for a
//! front-end that holds a bare id: devices and groups share one id namespace,
//! so asking the inventory settles it.

use std::fmt;

use serde::Serialize;

/// A device or a group, by id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Target {
    Device(String),
    Group(String),
}

impl Target {
    pub fn device(id: impl Into<String>) -> Self {
        Self::Device(id.into())
    }

    pub fn group(id: impl Into<String>) -> Self {
        Self::Group(id.into())
    }

    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Device(id) | Self::Group(id) => id,
        }
    }

    /// The route space this target lives in.
    pub(crate) fn space(&self) -> &'static str {
        match self {
            Self::Device(_) => "devices",
            Self::Group(_) => "groups",
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Device(id) => write!(f, "device {id}"),
            Self::Group(id) => write!(f, "group {id}"),
        }
    }
}

/// A body whose shape depends on the target: the device route answers with
/// `D`, the group route with `G`.
///
/// Serialized as whichever it holds, untagged, so what a front-end prints is
/// the server's body unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum PerTarget<D, G> {
    Device(D),
    Group(G),
}
