//! A device's configuration as structured log fields, for every span that is
//! about one device.
//!
//! [`device_span!`](crate::device_span) is the single list. A span that is
//! about a device opens through it rather than naming fields itself, so the
//! relay, the keepalive and any later per-device task describe a device the
//! same way, under the same field names, and a log backend can filter on any
//! of them without knowing which subsystem wrote the line.
//!
//! # What is left out, and how that stays true
//!
//! `username` and `password`: the credentials. The password is already
//! redacted by its `Debug`, but a log line is the wrong place for even half a
//! login, so neither is a field.
//!
//! The macro destructures [`DeviceConfig`](super::config::DeviceConfig)
//! *without* `..`. A field added to the struct is therefore a compile error
//! here until someone decides whether it is logged or skipped — the decision
//! cannot be forgotten, and in particular a new secret cannot leak by default.
//!
//! # Names and values
//!
//! Every field is the struct field's name under a `device_` prefix, except the
//! id, which keeps the plain key `device` that every existing line already
//! uses. The prefix keeps them from colliding with an inner span's own
//! `host`/`port` (the SSH connect span has both) once bunyan flattens the
//! span stack into one object.
//!
//! An optional wait renders `never`, matching what `None` means on every such
//! field (and what a bare `0` means in the file). A present wait renders as
//! `Duration`'s `Debug` — `30s`, `500ms` — so the unit travels with the number.

use std::collections::BTreeSet;
use std::fmt;
use std::time::Duration;

/// An optional wait: `never` for `None`, otherwise `30s`, `500ms`, ….
#[doc(hidden)]
pub struct Wait(pub Option<Duration>);

impl fmt::Display for Wait {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            None => f.write_str("never"),
            Some(wait) => write!(f, "{wait:?}"),
        }
    }
}

/// A field set as a comma-separated list, empty for none.
#[doc(hidden)]
pub struct List<'a>(pub &'a BTreeSet<String>);

impl fmt::Display for List<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for item in self.0 {
            if !first {
                f.write_str(",")?;
            }
            f.write_str(item)?;
            first = false;
        }
        Ok(())
    }
}

/// Open a span about one device, carrying every non-credential field of its
/// [`DeviceConfig`](crate::devices::config::DeviceConfig).
///
/// `device_span!(LEVEL, "name", &config)`, optionally followed by extra
/// fields in `tracing`'s own syntax: `device_span!(Level::INFO, "x", &c,
/// attempt = 3)`. Expands to `tracing::span!`, so the calling crate needs
/// `tracing` as a dependency. See [the module docs](crate::devices::log_fields).
#[macro_export]
macro_rules! device_span {
    ($level:expr, $name:expr, $config:expr $(, $($field:tt)+)?) => {{
        // Exhaustive on purpose — no `..`. See the module docs.
        let $crate::devices::config::DeviceConfig {
            uuid,
            id,
            host,
            port,
            username: _,
            password: _,
            connect_timeout,
            exchange_timeout,
            eager,
            sis_keepalive,
            eager_retry,
            cold_backoff,
            disabled_fields,
            auto_disable_after,
            self_heal,
        } = $config;
        ::tracing::span!(
            $level,
            $name,
            device = %id,
            device_uuid = %uuid,
            device_host = %host,
            device_port = *port,
            device_connect_timeout = ?connect_timeout,
            device_exchange_timeout = ?exchange_timeout,
            device_eager = *eager,
            device_sis_keepalive = %$crate::devices::log_fields::Wait(*sis_keepalive),
            device_eager_retry = %$crate::devices::log_fields::Wait(*eager_retry),
            device_cold_backoff = %$crate::devices::log_fields::Wait(*cold_backoff),
            device_disabled_fields = %$crate::devices::log_fields::List(disabled_fields),
            device_auto_disable_after = *auto_disable_after,
            device_self_heal = %$crate::devices::log_fields::Wait(*self_heal)
            $(, $($field)+)?
        )
    }};
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::time::Duration;

    use tracing::Level;
    use uuid::Uuid;

    use super::{List, Wait};
    use crate::devices::config::DeviceConfig;

    fn config() -> DeviceConfig {
        DeviceConfig {
            id: "atrium-101".into(),
            host: "10.0.0.7".into(),
            port: 22023,
            username: "admin".into(),
            password: "extron".into(),
            connect_timeout: Duration::from_secs(5),
            exchange_timeout: Duration::from_millis(500),
            eager: true,
            sis_keepalive: Some(Duration::from_secs(30)),
            eager_retry: None,
            cold_backoff: None,
            uuid: Uuid::nil(),
            disabled_fields: BTreeSet::from(["A".to_owned(), "B".to_owned()]),
            auto_disable_after: 3,
            self_heal: None,
        }
        .derive_uuid()
    }

    /// The field names a span opened by `device_span!` carries.
    fn field_names(extra: bool) -> Vec<String> {
        let config = config();
        tracing::subscriber::with_default(tracing_subscriber::registry(), || {
            let span = if extra {
                crate::device_span!(Level::INFO, "t", &config, attempt = 3)
            } else {
                crate::device_span!(Level::INFO, "t", &config)
            };
            span.metadata()
                .expect("an enabled span")
                .fields()
                .iter()
                .map(|f| f.name().to_owned())
                .collect()
        })
    }

    #[test]
    fn a_device_span_carries_the_config_but_no_credential() {
        let names = field_names(false);
        assert_eq!(names[0], "device", "the id keeps the plain key");
        assert_eq!(names.len(), 13, "every non-credential field: {names:?}");
        assert!(
            names
                .iter()
                .all(|n| !n.contains("password") && !n.contains("username")),
            "{names:?}"
        );
    }

    #[test]
    fn extra_fields_follow_the_config() {
        assert_eq!(
            field_names(true).last().map(String::as_str),
            Some("attempt")
        );
    }

    #[test]
    fn values_render_with_their_units() {
        assert_eq!(Wait(None).to_string(), "never");
        assert_eq!(Wait(Some(Duration::from_secs(30))).to_string(), "30s");
        assert_eq!(Wait(Some(Duration::from_millis(500))).to_string(), "500ms");
        let set = BTreeSet::from(["B".to_owned(), "A".to_owned()]);
        assert_eq!(List(&set).to_string(), "A,B");
        assert_eq!(List(&BTreeSet::new()).to_string(), "");
    }
}
