//! `sisctl mcp`: the operations as MCP tools, over stdio.
//!
//! Nothing here is declared per tool. The tool list is
//! [`OPERATIONS`](sismatic_client::ops::OPERATIONS) filtered by what this
//! process was allowed to expose: the name is the operation's with `_` for
//! `.`, the description is its summary, the input schema is the schemars
//! schema of the same input type the command parses, and the annotations come
//! from its [`Effect`]. A call parses its arguments into the same
//! [`Request`](crate::request::Request) the command line builds and runs it
//! through the same executor, so `record_start` *is* `sisctl record start`.
//!
//! # What an agent can do
//!
//! - `--read-only` exposes the reads and nothing else.
//! - Otherwise writes are exposed, except the destructive ones: `reboot`
//!   (ends a take), `device_rm`, `group_rm` and `inventory_reset` (cancel
//!   queued writes), and `config_patch` (can shrink retention). Each needs its
//!   class named in `--allow` (`reboot`, `inventory`, `config`).
//! - The server's own rules still apply on top: a metadata write during a
//!   recording, or a reboot of a recording device, is refused whoever asks.

use std::collections::BTreeSet;
use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    ToolAnnotations,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData, ServerHandler, ServiceExt};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sismatic_client::ops::{Effect, OPERATIONS, Operation};
use sismatic_client::{Client, ClientError};

use crate::inputs::{
    BodyInput, ExportInput, FieldInput, FieldsInput, FleetGroupsInput, FleetInput, HistoryInput,
    IdBodyInput, IdInput, NoInput, RecordInput, TargetInput, ValueInput, WaitInput,
};
use crate::output::exit_code;
use crate::request::{Follow, Recording, Request, duration, execute};

/// The classes `--allow` takes, from the table.
#[must_use]
pub fn allow_classes() -> BTreeSet<&'static str> {
    OPERATIONS.iter().filter_map(|op| op.allow).collect()
}

/// Which operations a server exposes.
#[derive(Debug, Clone)]
pub struct Exposure {
    pub read_only: bool,
    pub allow: BTreeSet<String>,
}

impl Exposure {
    #[must_use]
    pub fn exposes(&self, op: &Operation) -> bool {
        match op.effect {
            Effect::Read => true,
            _ if self.read_only => false,
            Effect::Write { .. } => true,
            Effect::Destructive { .. } => op.allow.is_some_and(|a| self.allow.contains(a)),
        }
    }
}

/// The MCP server.
#[derive(Clone)]
pub struct Mcp {
    client: Client,
    exposure: Arc<Exposure>,
}

fn schema<T: JsonSchema>() -> Arc<JsonObject> {
    let mut value = serde_json::to_value(schemars::schema_for!(T)).unwrap_or_else(|_| json!({}));
    if let Some(obj) = value.as_object_mut() {
        obj.remove("$schema");
        obj.remove("title");
        // A flattened struct lends the whole schema its own doc comment, which
        // describes one parameter, not the tool; the tool has its description.
        obj.remove("description");
        obj.entry("type").or_insert_with(|| json!("object"));
        obj.entry("properties").or_insert_with(|| json!({}));
    }
    Arc::new(value.as_object().cloned().unwrap_or_default())
}

/// The input schema of an operation's tool.
fn input_schema(name: &str) -> Arc<JsonObject> {
    match name {
        "fleet.devices" => schema::<FleetInput>(),
        "fleet.groups" => schema::<FleetGroupsInput>(),
        "read.fields" => schema::<FieldsInput>(),
        "read.field" => schema::<FieldInput>(),
        "read.history" => schema::<HistoryInput>(),
        "record.start" | "record.stop" | "record.pause" | "reboot" => schema::<RecordInput>(),
        "record.status" | "write.history" => schema::<TargetInput>(),
        "meta.set" | "setting.set" => schema::<ValueInput>(),
        "write.inspect" | "device.inspect" | "device.rm" | "group.inspect" | "group.rm" => {
            schema::<IdInput>()
        }
        "write.wait" => schema::<WaitInput>(),
        "device.add" | "group.add" | "config.patch" => schema::<BodyInput>(),
        "device.update" | "group.update" => schema::<IdBodyInput>(),
        "inventory.export" => schema::<ExportInput>(),
        _ => schema::<NoInput>(),
    }
}

/// The tool of one operation.
#[must_use]
pub fn tool(op: &Operation) -> Tool {
    let annotations = ToolAnnotations::with_title(op.summary)
        .read_only(op.effect.is_read())
        .destructive(op.effect.is_destructive())
        .idempotent(op.effect.is_idempotent())
        // Every tool acts on the recorders this server manages and nothing else.
        .open_world(false);
    Tool::new(op.tool_name(), op.summary, input_schema(op.name)).with_annotations(annotations)
}

fn parse<T: DeserializeOwned>(args: &JsonObject) -> Result<T, ClientError> {
    serde_json::from_value(Value::Object(args.clone()))
        .map_err(|e| ClientError::Invalid(format!("bad arguments: {e}")))
}

/// The request a tool call asks for.
///
/// # Errors
///
/// [`ClientError::Invalid`] for arguments that do not fit the tool's schema.
pub fn request(name: &str, args: &JsonObject) -> Result<Request, ClientError> {
    let follow = |i: &RecordInput| Follow::from_opts(&i.write);
    Ok(match name {
        "health" => Request::Health,
        "version" => Request::Version,
        "catalog.reads" => Request::CatalogReads,
        "catalog.writes" => Request::CatalogWrites,
        "fleet.devices" => Request::FleetDevices((&parse::<FleetInput>(args)?).into()),
        "fleet.groups" => Request::FleetGroups((&parse::<FleetGroupsInput>(args)?).into()),
        "read.fields" => {
            let i: FieldsInput = parse(args)?;
            Request::ReadFields(i.target.clone(), (&i).into())
        }
        "read.field" => {
            let i: FieldInput = parse(args)?;
            Request::ReadField(i.target.clone(), i.field.clone(), (&i).into())
        }
        "read.history" => {
            let i: HistoryInput = parse(args)?;
            Request::ReadHistory(i.target.clone(), i.field.clone(), (&i).into())
        }
        "record.start" | "record.stop" | "record.pause" => {
            let i: RecordInput = parse(args)?;
            let verb = match name {
                "record.start" => Recording::Start,
                "record.stop" => Recording::Stop,
                _ => Recording::Pause,
            };
            Request::Record(verb, i.target.clone(), follow(&i)?)
        }
        "reboot" => {
            let i: RecordInput = parse(args)?;
            Request::Reboot(i.target.clone(), follow(&i)?)
        }
        "record.status" => Request::RecordStatus(parse::<TargetInput>(args)?.target),
        "meta.set" | "setting.set" => {
            let i: ValueInput = parse(args)?;
            let how = Follow::from_opts(&i.write)?;
            if name == "meta.set" {
                Request::SetMeta(i.target, i.field, i.value, how)
            } else {
                Request::SetSetting(i.target, i.field, i.value, how)
            }
        }
        "write.inspect" => Request::WriteInspect(parse::<IdInput>(args)?.id),
        "write.wait" => {
            let i: WaitInput = parse(args)?;
            Request::WriteWait(i.ids, duration(i.timeout.as_deref())?)
        }
        "write.history" => Request::WriteHistory(parse::<TargetInput>(args)?.target),
        "device.list" => Request::DeviceList,
        "device.inspect" => Request::DeviceInspect(parse::<IdInput>(args)?.id),
        "device.add" => Request::DeviceAdd(Value::Object(parse::<BodyInput>(args)?.body)),
        "device.update" => {
            let i: IdBodyInput = parse(args)?;
            Request::DeviceUpdate(i.id, Value::Object(i.body))
        }
        "device.rm" => Request::DeviceRm(parse::<IdInput>(args)?.id),
        "group.list" => Request::GroupList,
        "group.inspect" => Request::GroupInspect(parse::<IdInput>(args)?.id),
        "group.add" => Request::GroupAdd(Value::Object(parse::<BodyInput>(args)?.body)),
        "group.update" => {
            let i: IdBodyInput = parse(args)?;
            Request::GroupUpdate(i.id, Value::Object(i.body))
        }
        "group.rm" => Request::GroupRm(parse::<IdInput>(args)?.id),
        "inventory.export" => Request::InventoryExport((&parse::<ExportInput>(args)?).into()),
        "inventory.reset" => Request::InventoryReset,
        "config.show" => Request::ConfigShow,
        "config.patch" => Request::ConfigPatch(Value::Object(parse::<BodyInput>(args)?.body)),
        "config.reload" => Request::ConfigReload,
        other => return Err(ClientError::Invalid(format!("no operation `{other}`"))),
    })
}

/// A failure as a tool result the agent reads: the message, plus the codes a
/// program can branch on.
fn failure(err: &ClientError) -> CallToolResult {
    let mut detail = json!({
        "error": err.to_string(),
        "exit_code": exit_code(err),
    });
    if let ClientError::Api {
        status,
        code,
        rejection,
        ..
    } = err
    {
        detail["status"] = json!(status);
        detail["code"] = json!(code);
        detail["rejection"] = json!(rejection);
    }
    if !err.records().is_empty() {
        detail["writes"] = json!(err.records());
    }
    let mut result = CallToolResult::error(vec![ContentBlock::text(err.to_string())]);
    result.structured_content = Some(detail);
    result
}

impl Mcp {
    #[must_use]
    pub fn new(client: Client, exposure: Exposure) -> Self {
        Self {
            client,
            exposure: Arc::new(exposure),
        }
    }

    /// The tools this server lists.
    #[must_use]
    pub fn tools(&self) -> Vec<Tool> {
        OPERATIONS
            .iter()
            .filter(|op| self.exposure.exposes(op))
            .map(tool)
            .collect()
    }

    async fn run(&self, name: &str, args: &JsonObject) -> CallToolResult {
        let request = match request(name, args) {
            Ok(r) => r,
            Err(e) => return failure(&e),
        };
        match execute(&self.client, request).await {
            Ok(out) => match out.raw {
                Some(text) => CallToolResult::success(vec![ContentBlock::text(text)]),
                None => {
                    // `structuredContent` must be an object; a bare value is
                    // wrapped so a client that validates it accepts it.
                    let value = if out.value.is_object() {
                        out.value
                    } else {
                        json!({ "result": out.value })
                    };
                    CallToolResult::structured(value)
                }
            },
            Err(e) => failure(&e),
        }
    }

    /// Serve on stdin and stdout until the client hangs up.
    ///
    /// # Errors
    ///
    /// When the MCP session cannot be set up or ends abnormally.
    pub async fn serve_stdio(self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let running = self.serve(rmcp::transport::stdio()).await?;
        running.waiting().await?;
        Ok(())
    }
}

const INSTRUCTIONS: &str = "\
Tools for Extron SIS recorders managed by one sismatic-server. Nothing here talks to a \
recorder directly: reads come from the server's store and carry an `at` timestamp saying how \
fresh they are; writes are queued by the server and performed by its relay.

- Ids: devices and groups share one namespace. Pass the id as `target`; set `device` or \
`group` to true to skip the lookup. `group_list` and `device_list` show what exists.
- Field names: `catalog_reads` lists readable fields, `catalog_writes` the writable metadata \
fields and settings. Case and - versus _ do not matter.
- Writes wait for the device's answer by default (`timeout`, default 30s). With \
`detach: true` they return write ids at once; follow them with `write_wait` or \
`write_inspect`.
- A write can be retried safely by passing the same `key` (idempotency key).
- The server refuses what the recorder's state forbids, e.g. metadata while recording, or a \
reboot while recording. The error's `rejection` says which rule applied.";

impl ServerHandler for Mcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("sisctl", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.tools()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let Some(op) = OPERATIONS
            .iter()
            .find(|op| op.tool_name() == request.name && self.exposure.exposes(op))
        else {
            return Err(ErrorData::invalid_params(
                format!("no tool named `{}`", request.name),
                None,
            ));
        };
        let args = request.arguments.unwrap_or_default();
        Ok(self.run(op.name, &args).await.into())
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        OPERATIONS
            .iter()
            .find(|op| op.tool_name() == name && self.exposure.exposes(op))
            .map(tool)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exposure(read_only: bool, allow: &[&str]) -> Exposure {
        Exposure {
            read_only,
            allow: allow.iter().map(|a| (*a).to_owned()).collect(),
        }
    }

    fn names(e: &Exposure) -> Vec<&'static str> {
        OPERATIONS
            .iter()
            .filter(|op| e.exposes(op))
            .map(|op| op.name)
            .collect()
    }

    /// `sisctl direct` reaches recorders without the server, so no MCP
    /// exposure may offer it, whatever is allowed. It is absent by
    /// construction (it is not an HTTP operation); this keeps it so.
    #[test]
    fn no_tool_reaches_a_recorder_directly() {
        let everything = names(&exposure(false, &["reboot", "inventory", "config"]));
        assert!(!everything.is_empty());
        assert!(
            everything.iter().all(|n| !n.contains("direct")),
            "{everything:?}"
        );
    }

    #[test]
    fn destructive_tools_need_their_class_named() {
        let default = names(&exposure(false, &[]));
        assert!(default.contains(&"record.start"));
        for hidden in [
            "reboot",
            "device.rm",
            "group.rm",
            "inventory.reset",
            "config.patch",
        ] {
            assert!(!default.contains(&hidden), "{hidden} exposed by default");
        }
        let allowed = names(&exposure(false, &["reboot"]));
        assert!(allowed.contains(&"reboot") && !allowed.contains(&"device.rm"));
        let read_only = names(&exposure(true, &[]));
        assert!(
            read_only
                .iter()
                .all(|n| crate::request::CATALOG_OPS.name != *n)
        );
        assert!(!read_only.contains(&"record.start"));
    }

    #[test]
    fn every_tool_parses_its_own_schema_shaped_minimum() {
        // Each tool's required properties, filled with strings, must parse into
        // a request: the schema and the parser are two views of one type.
        for op in OPERATIONS {
            let schema = input_schema(op.name);
            let mut args = JsonObject::new();
            if let Some(Value::Array(required)) = schema.get("required") {
                for key in required.iter().filter_map(Value::as_str) {
                    let value = match key {
                        "body" => json!({}),
                        "ids" => json!(["w-1"]),
                        _ => json!("x"),
                    };
                    args.insert(key.to_owned(), value);
                }
            }
            let parsed = request(op.name, &args);
            assert!(
                parsed.is_ok(),
                "{}: {:?} with {args:?}",
                op.name,
                parsed.err()
            );
            assert_eq!(parsed.unwrap().op().name, op.name);
        }
    }

    /// The tools an agent sees with every class allowed, as JSON. A change to a
    /// name, description, schema or hint shows up as a diff of this file;
    /// regenerate it with `UPDATE_GOLDEN=1 cargo test -p sisctl`.
    #[test]
    fn the_tool_list_matches_its_golden_file() {
        let all = exposure(false, &["reboot", "inventory", "config"]);
        let server_tools: Vec<Tool> = OPERATIONS
            .iter()
            .filter(|op| all.exposes(op))
            .map(tool)
            .collect();
        let mut actual = serde_json::to_string_pretty(&server_tools).expect("tools serialize");
        actual.push('\n');
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/mcp-tools.json");
        if std::env::var_os("UPDATE_GOLDEN").is_some() {
            std::fs::write(path, &actual).expect("write golden");
        }
        let golden = include_str!("../tests/fixtures/mcp-tools.json");
        assert!(
            golden == actual,
            "the MCP tool list changed; review it and regenerate with \
             `UPDATE_GOLDEN=1 cargo test -p sisctl`"
        );
    }
}
