use std::io::{self, Stdout, Write};

use serde::Deserialize;
use tracing::{Metadata, Subscriber, subscriber::set_global_default};
use tracing_bunyan_formatter::{BunyanFormattingLayer, JsonStorageLayer};
use tracing_log::LogTracer;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::{EnvFilter, Registry, layer::SubscriberExt};

pub fn get_subscriber(name: String, env_filter: String) -> impl Subscriber + Send + Sync {
    // Think: `RUST_LOG` wins when set and parses; `env_filter` is the fallback, so an operator
    // can change verbosity without a rebuild.
    let env_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(env_filter));
    let formatting_layer = BunyanFormattingLayer::new(name, DeviceSpanStdout);

    Registry::default()
        .with(env_filter)
        .with(JsonStorageLayer)
        .with(formatting_layer)
}

pub fn init_subscriber(subscriber: impl Subscriber + Send + Sync) {
    LogTracer::init().expect("Failed to set logger to redirect log events to tracing subscriber");
    set_global_default(subscriber).expect("Failed to set subscriber");
}

/// Standard output, except that a span's `[NAME - START]` / `[NAME - END]`
/// line names the device the span is about: `[SYNC - START] for device atrium-a`.
///
/// Done here because nowhere else can. The bunyan formatter spells a span's
/// message from the span's *name* alone (`format_span_context` in
/// `tracing-bunyan-formatter`), and a `tracing` span name is a `&'static str`
/// fixed at the callsite — so a per-device span (see `sismatic_core`'s
/// `device_span!`) cannot carry its id in the name. What the formatter does
/// offer is that every record reaches its writer whole, in one `write_all`,
/// through [`MakeWriter::make_writer_for`] with the record's metadata. Span
/// records are therefore recognizable before a byte is written, and those —
/// a few per device per configuration change — are the only ones touched.
/// Every event goes straight to stdout as before.
#[derive(Clone, Copy, Debug)]
struct DeviceSpanStdout;

impl<'a> MakeWriter<'a> for DeviceSpanStdout {
    type Writer = Record;

    fn make_writer(&'a self) -> Self::Writer {
        Record::Direct(io::stdout())
    }

    fn make_writer_for(&'a self, meta: &Metadata<'_>) -> Self::Writer {
        if meta.is_span() {
            Record::Span(Vec::new())
        } else {
            Record::Direct(io::stdout())
        }
    }
}

/// One record on its way to stdout: an event passed through, or a span record
/// held until it is complete (the writer is dropped) so its message can be
/// rewritten as a whole.
enum Record {
    Direct(Stdout),
    Span(Vec<u8>),
}

impl Write for Record {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Direct(out) => out.write(buf),
            Self::Span(record) => record.write(buf),
        }
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        // `Stdout::write_all` takes the lock once for the whole record, which is
        // what keeps concurrent records from interleaving; forwarded so that
        // stays true.
        match self {
            Self::Direct(out) => out.write_all(buf),
            Self::Span(record) => record.write_all(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Direct(out) => out.flush(),
            Self::Span(_) => Ok(()),
        }
    }
}

impl Drop for Record {
    fn drop(&mut self) {
        if let Self::Span(record) = self
            && !record.is_empty()
        {
            let named = name_device(record);
            // Nowhere to report a failed write to the log from the log writer.
            let _ = io::stdout().write_all(named.as_deref().unwrap_or(record));
        }
    }
}

/// `record` with ` for device <id>` appended to its message, when it is a JSON
/// object with a string `msg` and a string `device`; `None` (write it as it is)
/// otherwise.
///
/// The record is edited as text rather than re-serialized, so the key order the
/// formatter chose — `v`, `name`, `msg`, … — survives. The `msg` entry is found
/// by its own serialization, which is exact: `serde_json` wrote it, and writes
/// a string the same way every time.
fn name_device(record: &[u8]) -> Option<Vec<u8>> {
    #[derive(Deserialize)]
    struct Head {
        msg: String,
        device: Option<String>,
    }
    let head: Head = serde_json::from_slice(record).ok()?;
    let device = head.device?;
    let text = std::str::from_utf8(record).ok()?;
    let old = format!("\"msg\":{}", serde_json::to_string(&head.msg).ok()?);
    let new = format!(
        "\"msg\":{}",
        serde_json::to_string(&format!("{} for device {device}", head.msg)).ok()?
    );
    text.contains(&old)
        .then(|| text.replacen(&old, &new, 1).into_bytes())
}

#[cfg(test)]
mod tests {
    use super::name_device;

    fn named(record: &str) -> Option<String> {
        name_device(record.as_bytes()).map(|bytes| String::from_utf8(bytes).expect("utf-8"))
    }

    #[test]
    fn a_device_span_names_its_device_and_keeps_its_key_order() {
        let record = concat!(
            r#"{"v":0,"name":"sismatic-server","msg":"[SYNC - START]","level":30,"#,
            r#""device_host":"10.0.0.7","device":"atrium-a"}"#,
            "\n"
        );
        assert_eq!(
            named(record).as_deref(),
            Some(concat!(
                r#"{"v":0,"name":"sismatic-server","msg":"[SYNC - START] for device atrium-a","level":30,"#,
                r#""device_host":"10.0.0.7","device":"atrium-a"}"#,
                "\n"
            ))
        );
    }

    #[test]
    fn a_span_about_no_device_is_left_alone() {
        assert_eq!(
            named(r#"{"msg":"[SYNC_SHUTDOWN - START]","level":30}"#),
            None
        );
    }

    #[test]
    fn a_device_that_needs_escaping_still_matches() {
        assert_eq!(
            named(r#"{"msg":"[INTENT_RELAY - END]","device":"hall \"a\""}"#).as_deref(),
            Some(r#"{"msg":"[INTENT_RELAY - END] for device hall \"a\"","device":"hall \"a\""}"#)
        );
    }

    #[test]
    fn a_record_that_is_not_json_is_left_alone() {
        assert_eq!(named("not a record"), None);
    }
}
