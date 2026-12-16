//! The inputs of every operation, as one set of types for both front-ends.
//!
//! Each struct derives clap's `Args` for the command line and serde plus
//! schemars for MCP, so a parameter is declared once and its doc comment is
//! both its `--help` line and its description in the tool's input schema. An
//! MCP tool therefore takes exactly the parameters the command does, under the
//! same names (`--where` is `"where"`, `-d` is `"detach"`).
//!
//! The few that cannot be shared say why where they are declared: a command
//! line takes a body from a file, and a tool takes it inline.

use clap::Args;
use schemars::JsonSchema;
use serde::Deserialize;

/// A device or group, by id.
#[derive(Debug, Clone, Args, Deserialize, JsonSchema)]
pub struct TargetArg {
    /// The device or group id. Devices and groups share one id namespace, so
    /// the id alone says which; the device and group flags skip the lookup.
    pub target: String,
    /// The id names a device.
    #[arg(long, conflicts_with = "group")]
    #[serde(default)]
    pub device: bool,
    /// The id names a group.
    #[arg(long)]
    #[serde(default)]
    pub group: bool,
}

/// How a write is followed.
#[derive(Debug, Clone, Default, Args, Deserialize, JsonSchema)]
pub struct WriteOpts {
    /// Return as soon as the server accepts the write, with its ids, instead of
    /// waiting for the device's answer.
    #[arg(short = 'd', long)]
    #[serde(default)]
    pub detach: bool,
    /// How long to wait for the outcome, e.g. 30s or 2m. Default 30s.
    #[arg(long, value_name = "DURATION")]
    #[serde(default)]
    pub timeout: Option<String>,
    /// Idempotency key. Repeat a key to retry a write safely, even from another
    /// process; the server returns the original write for it. Default: a fresh
    /// random key.
    #[arg(long, value_name = "KEY")]
    #[serde(default)]
    pub key: Option<String>,
}

/// Narrowing by value, as the server's `where` and `filter` parameters take it.
#[derive(Debug, Clone, Default, Args, Deserialize, JsonSchema)]
pub struct Narrow {
    /// Keep a read only if it matches, e.g. RUNNING_STATE:stopped.
    #[arg(long = "where", value_name = "PREDICATES")]
    #[serde(default, rename = "where")]
    pub predicates: Option<String>,
    /// Keep only the elements of a list value that match, e.g.
    /// RECORDING_EVENTS.state:archive_failed.
    #[arg(long, value_name = "PREDICATES")]
    #[serde(default)]
    pub filter: Option<String>,
}

#[derive(Debug, Clone, Args, Deserialize, JsonSchema)]
pub struct TargetInput {
    #[command(flatten)]
    #[serde(flatten)]
    pub target: TargetArg,
}

#[derive(Debug, Clone, Args, Deserialize, JsonSchema)]
pub struct FieldsInput {
    #[command(flatten)]
    #[serde(flatten)]
    pub target: TargetArg,
    #[command(flatten)]
    #[serde(flatten)]
    pub narrow: Narrow,
}

#[derive(Debug, Clone, Args, Deserialize, JsonSchema)]
pub struct FieldInput {
    #[command(flatten)]
    #[serde(flatten)]
    pub target: TargetArg,
    /// The field, e.g. RUNNING_STATE or firmware. Case and - versus _ do not
    /// matter; `sisctl catalog reads` lists them.
    pub field: String,
    #[command(flatten)]
    #[serde(flatten)]
    pub narrow: Narrow,
}

#[derive(Debug, Clone, Args, Deserialize, JsonSchema)]
pub struct HistoryInput {
    #[command(flatten)]
    #[serde(flatten)]
    pub target: TargetArg,
    /// The field, e.g. RUNNING_STATE.
    pub field: String,
    /// Earliest read, RFC 3339, e.g. 2026-12-15T00:00:00Z.
    #[arg(long, value_name = "TIME")]
    #[serde(default)]
    pub start: Option<String>,
    /// Latest read, RFC 3339.
    #[arg(long, value_name = "TIME")]
    #[serde(default)]
    pub end: Option<String>,
    /// At most this many reads, newest first.
    #[arg(long)]
    #[serde(default)]
    pub limit: Option<u32>,
    #[command(flatten)]
    #[serde(flatten)]
    pub narrow: Narrow,
}

#[derive(Debug, Clone, Default, Args, Deserialize, JsonSchema)]
pub struct FleetInput {
    /// Only these fields, comma-separated, e.g. RUNNING_STATE,FIRMWARE.
    #[arg(long)]
    #[serde(default)]
    pub fields: Option<String>,
    /// Only these devices, comma-separated.
    #[arg(long)]
    #[serde(default)]
    pub devices: Option<String>,
    /// Only the members of this group.
    #[arg(long)]
    #[serde(default)]
    pub group: Option<String>,
    #[command(flatten)]
    #[serde(flatten)]
    pub narrow: Narrow,
    /// At most this many devices per page.
    #[arg(long)]
    #[serde(default)]
    pub limit: Option<u32>,
    /// Continue after this device id (the previous page's `next`).
    #[arg(long)]
    #[serde(default)]
    pub after: Option<String>,
}

#[derive(Debug, Clone, Default, Args, Deserialize, JsonSchema)]
pub struct FleetGroupsInput {
    /// Only these fields, comma-separated.
    #[arg(long)]
    #[serde(default)]
    pub fields: Option<String>,
    /// Only these groups, comma-separated.
    #[arg(long)]
    #[serde(default)]
    pub groups: Option<String>,
    #[command(flatten)]
    #[serde(flatten)]
    pub narrow: Narrow,
    /// Only groups in this state: in_sync, drifted or unknown.
    #[arg(long)]
    #[serde(default)]
    pub sync: Option<String>,
    /// At most this many groups per page.
    #[arg(long)]
    #[serde(default)]
    pub limit: Option<u32>,
    /// Continue after this group id (the previous page's `next`).
    #[arg(long)]
    #[serde(default)]
    pub after: Option<String>,
}

#[derive(Debug, Clone, Args, Deserialize, JsonSchema)]
pub struct RecordInput {
    #[command(flatten)]
    #[serde(flatten)]
    pub target: TargetArg,
    #[command(flatten)]
    #[serde(flatten)]
    pub write: WriteOpts,
}

#[derive(Debug, Clone, Args, Deserialize, JsonSchema)]
pub struct ValueInput {
    #[command(flatten)]
    #[serde(flatten)]
    pub target: TargetArg,
    /// The field, e.g. title. `sisctl catalog writes` lists them.
    pub field: String,
    /// The value to write.
    pub value: String,
    #[command(flatten)]
    #[serde(flatten)]
    pub write: WriteOpts,
}

#[derive(Debug, Clone, Args, Deserialize, JsonSchema)]
pub struct IdInput {
    /// The id.
    pub id: String,
}

#[derive(Debug, Clone, Args, Deserialize, JsonSchema)]
pub struct WaitInput {
    /// Write ids, as a write printed them.
    #[arg(required = true)]
    pub ids: Vec<String>,
    /// How long to wait, e.g. 30s or 2m. Default 30s.
    #[arg(long, value_name = "DURATION")]
    #[serde(default)]
    pub timeout: Option<String>,
}

#[derive(Debug, Clone, Default, Args, Deserialize, JsonSchema)]
pub struct ExportInput {
    /// toml (the default), yaml or json.
    #[arg(long)]
    #[serde(default)]
    pub format: Option<String>,
    /// Write each device's auto-disabled fields into its disabled_fields.
    #[arg(long)]
    #[serde(default)]
    pub promote_auto_disabled_fields_to_disabled_fields: bool,
    /// Include passwords. Off by default, so an export is safe to share.
    #[arg(long)]
    #[serde(default)]
    pub include_secrets: bool,
}

// ---- bodies: a file on the command line, inline in a tool call

/// A body from a file: YAML, TOML or JSON by extension, `-` for JSON or YAML
/// on stdin.
#[derive(Debug, Clone, Args)]
pub struct FileInput {
    /// The file holding the body, or - for stdin.
    #[arg(short = 'f', long = "file", value_name = "FILE")]
    pub file: std::path::PathBuf,
}

#[derive(Debug, Clone, Args)]
pub struct IdFileInput {
    /// The id.
    pub id: String,
    #[command(flatten)]
    pub file: FileInput,
}

/// A body inline, for a tool call.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct BodyInput {
    /// The body, as the server's route takes it. For a device: host (required),
    /// id, port, username, password, eager, disabled_fields and the timing keys
    /// of a devices file entry. For a group: devices (required), id,
    /// barrier_timeout_secs, barrier.
    pub body: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct IdBodyInput {
    /// The id.
    pub id: String,
    /// The body, as for the matching add.
    pub body: serde_json::Map<String, serde_json::Value>,
}

/// An empty input, for operations that take none.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoInput {}
