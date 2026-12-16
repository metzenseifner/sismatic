//! Printing a result: a table for a person, JSON or YAML for a program.
//!
//! JSON is the server's body as it arrived (re-serialized from the DTO, so
//! field for field the same), which is also what an MCP tool returns. The
//! table is a view of it: a few columns per operation, chosen for scanning,
//! with YAML as the fallback for a body that is not a list.

use std::fmt::Write as _;

use serde_json::Value;
use sismatic_client::ClientError;
use sismatic_client::api::ErrorCode;

use crate::request::{Output, Request};

/// The three formats `-o` takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    Table,
    Json,
    Yaml,
}

/// Render `out` for `request` in `format`.
#[must_use]
pub fn render(request: &Request, out: &Output, format: Format, quiet: bool) -> String {
    if let Some(raw) = &out.raw {
        return raw.clone();
    }
    if quiet {
        let mut s = out.ids.join("\n");
        if !s.is_empty() {
            s.push('\n');
        }
        return s;
    }
    match format {
        Format::Json => {
            let mut s = serde_json::to_string_pretty(&out.value).unwrap_or_default();
            s.push('\n');
            s
        }
        Format::Yaml => yaml(&out.value),
        Format::Table => table_for(request, &out.value).unwrap_or_else(|| yaml(&out.value)),
    }
}

fn yaml(value: &Value) -> String {
    serde_saphyr::to_string(value).unwrap_or_else(|_| {
        let mut s = serde_json::to_string_pretty(value).unwrap_or_default();
        s.push('\n');
        s
    })
}

/// A read value, `{type, value}` on the wire, as one cell.
fn cell_value(v: &Value) -> String {
    let inner = v.get("value").unwrap_or(v);
    match (v.get("type").and_then(Value::as_str), inner) {
        (Some("recording_events"), Value::Array(items)) => format!("{} events", items.len()),
        (Some("alarms"), Value::Array(items)) if items.is_empty() => "none".to_owned(),
        (Some("alarms"), Value::Array(items)) => items
            .iter()
            .map(|a| format!("{}:{}", text(&a["name"]), text(&a["level"])))
            .collect::<Vec<_>>()
            .join(", "),
        _ => text(inner),
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::Null => "-".to_owned(),
        Value::String(s) => s.clone(),
        Value::Array(items) => items.iter().map(text).collect::<Vec<_>>().join(","),
        other => other.to_string(),
    }
}

/// A write status as one cell: the state, then the echo or the reason.
fn status_cell(status: &Value) -> (String, String) {
    let state = text(&status["state"]);
    let detail = match state.as_str() {
        "succeeded" => cell_value(&status["value"]),
        "failed" | "canceled" => text(&status["reason"]),
        _ => String::new(),
    };
    (state, detail)
}

fn table(header: &[&str], rows: &[Vec<String>]) -> String {
    let mut widths: Vec<usize> = header.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (w, cell) in widths.iter_mut().zip(row) {
            *w = (*w).max(cell.chars().count());
        }
    }
    let mut s = String::new();
    let line = |s: &mut String, cells: &mut dyn Iterator<Item = String>| {
        let cells: Vec<String> = cells.collect();
        let last = cells.len().saturating_sub(1);
        for (i, (cell, w)) in cells.iter().zip(&widths).enumerate() {
            if i == last {
                s.push_str(cell);
            } else {
                let _ = write!(s, "{cell:<w$}  ");
            }
        }
        s.push('\n');
    };
    line(&mut s, &mut header.iter().map(|h| (*h).to_owned()));
    for row in rows {
        line(&mut s, &mut row.iter().cloned());
    }
    s
}

fn items<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map_or(&[], Vec::as_slice)
}

fn records_table(v: &Value) -> String {
    let rows: Vec<Vec<String>> = items(v, "writes")
        .iter()
        .map(|r| {
            let (state, detail) = status_cell(&r["status"]);
            vec![text(&r["device"]), text(&r["id"]), state, detail]
        })
        .collect();
    table(&["DEVICE", "WRITE", "STATE", "RESULT"], &rows)
}

fn table_for(request: &Request, v: &Value) -> Option<String> {
    Some(match request {
        Request::Health => format!("{}\n", text(&v["status"])),
        Request::Version => format!(
            "Client: {}\nServer: {}\nHost:   {}\n",
            text(&v["client"]),
            text(&v["server"]),
            text(&v["host"])
        ),
        Request::CatalogReads => table(
            &["FIELD", "ALIASES", "DESCRIPTION"],
            &items(v, "fields")
                .iter()
                .map(|f| {
                    vec![
                        text(&f["name"]),
                        text(&f["aliases"]),
                        text(&f["description"]),
                    ]
                })
                .collect::<Vec<_>>(),
        ),
        Request::CatalogWrites => {
            let mut rows = Vec::new();
            for kind in ["commands", "metadata", "settings"] {
                for f in items(v, kind) {
                    rows.push(vec![kind.to_owned(), text(&f["name"]), text(&f["aliases"])]);
                }
            }
            table(&["KIND", "NAME", "ALIASES"], &rows)
        }
        Request::CatalogOps => table(
            &["OPERATION", "EFFECT", "SUMMARY"],
            &items(v, "operations")
                .iter()
                .map(|o| {
                    let effect = text(&o["effect"]["kind"]);
                    vec![text(&o["name"]), effect, text(&o["summary"])]
                })
                .collect::<Vec<_>>(),
        ),
        Request::DeviceList | Request::InventoryReset => table(
            &["ID", "HOST", "PORT", "STATUS", "EAGER"],
            &items(v, "devices")
                .iter()
                .map(|d| {
                    vec![
                        text(&d["id"]),
                        text(&d["host"]),
                        text(&d["port"]),
                        text(&d["status"]),
                        text(&d["eager"]),
                    ]
                })
                .collect::<Vec<_>>(),
        ),
        Request::GroupList => table(
            &["ID", "MEMBERS", "BARRIER"],
            &items(v, "groups")
                .iter()
                .map(|g| vec![text(&g["id"]), text(&g["members"]), text(&g["barrier"])])
                .collect::<Vec<_>>(),
        ),
        Request::FleetDevices(_) => {
            let mut rows = Vec::new();
            for d in items(v, "devices") {
                for r in items(d, "latest") {
                    rows.push(vec![
                        text(&d["device"]),
                        text(&r["field"]),
                        cell_value(&r["value"]),
                        text(&r["at"]),
                    ]);
                }
            }
            table(&["DEVICE", "FIELD", "VALUE", "AT"], &rows)
        }
        Request::FleetGroups(_) => {
            let mut rows = Vec::new();
            for g in items(v, "groups") {
                for f in items(g, "fields") {
                    rows.push(vec![
                        text(&g["group"]),
                        text(&f["field"]),
                        text(&f["sync"]),
                        text(&f["uniform"]),
                    ]);
                }
            }
            table(&["GROUP", "FIELD", "SYNC", "UNIFORM"], &rows)
        }
        Request::ReadFields(..) | Request::ReadHistory(..) if v.get("reads").is_some() => table(
            &["FIELD", "VALUE", "AT"],
            &items(v, "reads")
                .iter()
                .map(|r| vec![text(&r["field"]), cell_value(&r["value"]), text(&r["at"])])
                .collect::<Vec<_>>(),
        ),
        Request::ReadFields(..) => table(
            &["FIELD", "SYNC", "UNIFORM", "EXPECTED"],
            &items(v, "fields")
                .iter()
                .map(|f| {
                    vec![
                        text(&f["field"]),
                        text(&f["sync"]),
                        text(&f["uniform"]),
                        f["expected"]
                            .get("value")
                            .map_or_else(|| "-".to_owned(), cell_value),
                    ]
                })
                .collect::<Vec<_>>(),
        ),
        Request::ReadField(..) if v.get("members").is_some() => table(
            &["DEVICE", "VALUE", "SYNC", "AT"],
            &items(v, "members")
                .iter()
                .map(|m| {
                    vec![
                        text(&m["device"]),
                        m["read"]
                            .get("value")
                            .map_or_else(|| "-".to_owned(), cell_value),
                        text(&m["sync"]),
                        text(&m["read"]["at"]),
                    ]
                })
                .collect::<Vec<_>>(),
        ),
        Request::ReadField(..) => table(
            &["DEVICE", "FIELD", "VALUE", "AT"],
            &[vec![
                text(&v["device"]),
                text(&v["field"]),
                cell_value(&v["value"]),
                text(&v["at"]),
            ]],
        ),
        Request::ReadHistory(..) => {
            let mut rows = Vec::new();
            for m in items(v, "members") {
                for r in items(m, "reads") {
                    rows.push(vec![
                        text(&m["device"]),
                        cell_value(&r["value"]),
                        text(&r["at"]),
                    ]);
                }
            }
            table(&["DEVICE", "VALUE", "AT"], &rows)
        }
        Request::Record(..)
        | Request::SetMeta(..)
        | Request::SetSetting(..)
        | Request::Reboot(..)
            if v.get("idempotency_key").is_some() =>
        {
            let mut s = table(
                &["DEVICE", "WRITE", "EPOCH"],
                &items(v, "writes")
                    .iter()
                    .map(|w| vec![text(&w["device"]), text(&w["id"]), text(&w["epoch"])])
                    .collect::<Vec<_>>(),
            );
            if let Some(batch) = v["batch"].as_str() {
                let _ = writeln!(s, "batch {batch}: the members act together");
            }
            s
        }
        Request::Record(..)
        | Request::SetMeta(..)
        | Request::SetSetting(..)
        | Request::Reboot(..)
        | Request::WriteInspect(_)
        | Request::WriteWait(..) => records_table(v),
        Request::WriteHistory(_) => {
            let mut rows = Vec::new();
            let mut push = |device: &Value, w: &Value| {
                let (state, detail) = status_cell(&w["status"]);
                rows.push(vec![
                    text(device),
                    text(&w["id"]),
                    text(&w["intent"]["kind"]),
                    state,
                    detail,
                    text(&w["updated_at"]),
                ]);
            };
            if v.get("members").is_some() {
                for m in items(v, "members") {
                    for w in items(m, "writes") {
                        push(&m["device"], w);
                    }
                }
            } else {
                for w in items(v, "writes") {
                    push(&w["device"], w);
                }
            }
            table(
                &["DEVICE", "WRITE", "INTENT", "STATE", "RESULT", "UPDATED"],
                &rows,
            )
        }
        Request::RecordStatus(_) if v.get("members").is_some() => table(
            &["DEVICE", "STATE", "EPOCH"],
            &items(v, "members")
                .iter()
                .map(|m| {
                    vec![
                        text(&m["device"]),
                        text(&m["desired_recording_state"]),
                        text(&m["epoch"]),
                    ]
                })
                .collect::<Vec<_>>(),
        ),
        Request::RecordStatus(_) => table(
            &["STATE", "EPOCH"],
            &[vec![text(&v["desired_recording_state"]), text(&v["epoch"])]],
        ),
        _ => return None,
    })
}

/// The process exit status for an error. Stable: scripts branch on these.
///
/// | code | meaning |
/// |------|---------|
/// | 1 | any other failure |
/// | 2 | usage: a bad flag, a bad value, or the server refusing the request as malformed |
/// | 3 | no such device, group, write or field |
/// | 4 | refused by the device's current state (already recording, metadata frozen, …) |
/// | 5 | the device was reached and the exchange failed |
/// | 6 | a write failed |
/// | 7 | a write was canceled because its device left the fleet |
/// | 8 | timed out waiting for a write; it is still queued |
/// | 9 | the server could not be reached |
#[must_use]
pub fn exit_code(err: &ClientError) -> u8 {
    match err {
        ClientError::Invalid(_) => 2,
        ClientError::Api { code, status, .. } => match code {
            Some(ErrorCode::BadInstruction | ErrorCode::BadRequest) => 2,
            Some(ErrorCode::UnknownDevice | ErrorCode::NotFound) => 3,
            Some(ErrorCode::Conflict | ErrorCode::UnsupportedSchemaVersion) => 4,
            Some(ErrorCode::DeviceError) => 5,
            Some(ErrorCode::Internal) => 1,
            None => match status {
                400 => 2,
                404 => 3,
                409 => 4,
                _ => 1,
            },
        },
        ClientError::WriteFailed { .. } => 6,
        ClientError::WriteCanceled { .. } => 7,
        ClientError::WaitTimedOut { .. } => 8,
        ClientError::Unreachable { .. } => 9,
        ClientError::Transport { .. } | ClientError::Decode { .. } => 1,
    }
}
