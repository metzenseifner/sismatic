//! One request type, one executor.
//!
//! The command line and the MCP server both turn their input into a
//! [`Request`] and hand it to [`execute`], so a command and the tool of the
//! same name cannot behave differently: they are the same code from the
//! parsed input on. [`Request::op`] ties each variant to its entry in
//! [`OPERATIONS`](sismatic_client::ops::OPERATIONS), which is where the name,
//! the summary and the safety class come from.

use std::time::Duration;

use serde_json::{Value, json};
use sismatic_api_types::{FilterQuery, FleetGroupQuery, FleetQuery, ReadQuery, Timestamp};
use sismatic_client::ops::{OPERATIONS, Operation, operation};
use sismatic_client::{Client, ClientError, Export, Submission, Target, Wait};

use crate::inputs::{
    ExportInput, FieldInput, FieldsInput, FleetGroupsInput, FleetInput, HistoryInput, Narrow,
    TargetArg, WriteOpts,
};

/// The default wait for a write's outcome.
pub const DEFAULT_WAIT: Duration = Duration::from_secs(30);

/// Which recording command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recording {
    Start,
    Stop,
    Pause,
}

/// A write that is followed to its outcome unless detached.
#[derive(Debug, Clone)]
pub struct Follow {
    pub detach: bool,
    pub timeout: Duration,
    pub key: Option<String>,
}

impl Follow {
    pub fn from_opts(opts: &WriteOpts) -> Result<Self, ClientError> {
        Ok(Self {
            detach: opts.detach,
            timeout: duration(opts.timeout.as_deref())?,
            key: opts.key.clone(),
        })
    }
}

/// Everything sisctl can ask of the server.
#[derive(Debug, Clone)]
pub enum Request {
    Health,
    Version,
    CatalogReads,
    CatalogWrites,
    CatalogOps,
    FleetDevices(FleetQuery),
    FleetGroups(FleetGroupQuery),
    ReadFields(TargetArg, FilterQuery),
    ReadField(TargetArg, String, FilterQuery),
    ReadHistory(TargetArg, String, ReadQuery),
    Record(Recording, TargetArg, Follow),
    RecordStatus(TargetArg),
    SetMeta(TargetArg, String, String, Follow),
    SetSetting(TargetArg, String, String, Follow),
    Reboot(TargetArg, Follow),
    WriteInspect(String),
    WriteWait(Vec<String>, Duration),
    WriteHistory(TargetArg),
    DeviceList,
    DeviceInspect(String),
    DeviceAdd(Value),
    DeviceUpdate(String, Value),
    DeviceRm(String),
    GroupList,
    GroupInspect(String),
    GroupAdd(Value),
    GroupUpdate(String, Value),
    GroupRm(String),
    InventoryExport(Export),
    InventoryReset,
    ConfigShow,
    ConfigPatch(Value),
    ConfigReload,
}

impl Request {
    /// The operation this request is an instance of.
    #[must_use]
    pub fn op(&self) -> &'static Operation {
        let name = match self {
            Self::Health => "health",
            Self::Version => "version",
            Self::CatalogReads => "catalog.reads",
            Self::CatalogWrites => "catalog.writes",
            Self::CatalogOps => "catalog.ops",
            Self::FleetDevices(_) => "fleet.devices",
            Self::FleetGroups(_) => "fleet.groups",
            Self::ReadFields(..) => "read.fields",
            Self::ReadField(..) => "read.field",
            Self::ReadHistory(..) => "read.history",
            Self::Record(Recording::Start, ..) => "record.start",
            Self::Record(Recording::Stop, ..) => "record.stop",
            Self::Record(Recording::Pause, ..) => "record.pause",
            Self::RecordStatus(_) => "record.status",
            Self::SetMeta(..) => "meta.set",
            Self::SetSetting(..) => "setting.set",
            Self::Reboot(..) => "reboot",
            Self::WriteInspect(_) => "write.inspect",
            Self::WriteWait(..) => "write.wait",
            Self::WriteHistory(_) => "write.history",
            Self::DeviceList => "device.list",
            Self::DeviceInspect(_) => "device.inspect",
            Self::DeviceAdd(_) => "device.add",
            Self::DeviceUpdate(..) => "device.update",
            Self::DeviceRm(_) => "device.rm",
            Self::GroupList => "group.list",
            Self::GroupInspect(_) => "group.inspect",
            Self::GroupAdd(_) => "group.add",
            Self::GroupUpdate(..) => "group.update",
            Self::GroupRm(_) => "group.rm",
            Self::InventoryExport(_) => "inventory.export",
            Self::InventoryReset => "inventory.reset",
            Self::ConfigShow => "config.show",
            Self::ConfigPatch(_) => "config.patch",
            Self::ConfigReload => "config.reload",
        };
        // `catalog.ops` is local: it describes this binary, not the server.
        operation(name).unwrap_or(&CATALOG_OPS)
    }

    /// What a confirmation prompt says this request is about to do.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Reboot(t, _) => format!("reboot {}", t.target),
            Self::DeviceRm(id) => format!("remove device {id} and cancel its queued writes"),
            Self::GroupRm(id) => format!("remove group {id}"),
            Self::InventoryReset => {
                "drop every runtime inventory change and go back to the devices file".to_owned()
            }
            Self::ConfigPatch(_) => "change the server's settings".to_owned(),
            other => other.op().summary.to_owned(),
        }
    }
}

/// The entry `catalog.ops` would have if it were a server operation.
pub static CATALOG_OPS: Operation = Operation {
    name: "catalog.ops",
    summary: "List the operations sisctl offers, with their routes and safety class",
    effect: sismatic_client::ops::Effect::Read,
    allow: None,
    routes: &[],
};

/// What [`execute`] produced: the value to print, and what `-q` prints.
#[derive(Debug, Clone)]
pub struct Output {
    pub value: Value,
    /// Ids a quiet listing prints, one per line.
    pub ids: Vec<String>,
    /// A body the server sent as text, printed as it is (an inventory export).
    pub raw: Option<String>,
}

impl Output {
    fn value(value: Value) -> Self {
        Self {
            value,
            ids: Vec::new(),
            raw: None,
        }
    }

    fn ids(mut self, ids: Vec<String>) -> Self {
        self.ids = ids;
        self
    }
}

fn to_value<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// Parse a duration such as `30s`; `None` is [`DEFAULT_WAIT`].
pub fn duration(text: Option<&str>) -> Result<Duration, ClientError> {
    match text {
        None => Ok(DEFAULT_WAIT),
        Some(text) => humantime::parse_duration(text.trim())
            .map_err(|e| ClientError::Invalid(format!("timeout `{text}`: {e}; try 30s or 2m"))),
    }
}

/// A target as the server needs it: resolved by lookup unless the caller
/// said which it is.
async fn target(client: &Client, arg: &TargetArg) -> Result<Target, ClientError> {
    if arg.device {
        Ok(Target::device(&arg.target))
    } else if arg.group {
        Ok(Target::group(&arg.target))
    } else {
        client.resolve(&arg.target).await
    }
}

impl From<&Narrow> for FilterQuery {
    fn from(n: &Narrow) -> Self {
        Self {
            filter: n.filter.clone(),
            predicates: n.predicates.clone(),
        }
    }
}

impl From<&FieldsInput> for FilterQuery {
    fn from(i: &FieldsInput) -> Self {
        (&i.narrow).into()
    }
}

impl From<&FieldInput> for FilterQuery {
    fn from(i: &FieldInput) -> Self {
        (&i.narrow).into()
    }
}

impl From<&HistoryInput> for ReadQuery {
    fn from(i: &HistoryInput) -> Self {
        Self {
            field: None,
            start: i.start.clone().map(Timestamp),
            end: i.end.clone().map(Timestamp),
            predicates: i.narrow.predicates.clone(),
            filter: i.narrow.filter.clone(),
            limit: i.limit,
        }
    }
}

impl From<&FleetInput> for FleetQuery {
    fn from(i: &FleetInput) -> Self {
        Self {
            fields: i.fields.clone(),
            devices: i.devices.clone(),
            group: i.group.clone(),
            predicates: i.narrow.predicates.clone(),
            filter: i.narrow.filter.clone(),
            limit: i.limit,
            after: i.after.clone(),
        }
    }
}

impl From<&FleetGroupsInput> for FleetGroupQuery {
    fn from(i: &FleetGroupsInput) -> Self {
        Self {
            fields: i.fields.clone(),
            groups: i.groups.clone(),
            predicates: i.narrow.predicates.clone(),
            filter: i.narrow.filter.clone(),
            sync: i.sync.clone(),
            limit: i.limit,
            after: i.after.clone(),
        }
    }
}

impl From<&ExportInput> for Export {
    fn from(i: &ExportInput) -> Self {
        Self {
            format: i.format.clone(),
            promote_auto_disabled_fields_to_disabled_fields: i
                .promote_auto_disabled_fields_to_disabled_fields,
            include_secrets: i.include_secrets,
        }
    }
}

/// Follow `submission` unless detached.
async fn follow(
    client: &Client,
    submission: Submission,
    how: &Follow,
) -> Result<Output, ClientError> {
    let ids: Vec<String> = submission.ids().map(str::to_owned).collect();
    if how.detach {
        return Ok(Output::value(to_value(&submission)).ids(ids));
    }
    let records = client.wait(&submission, Wait::timeout(how.timeout)).await?;
    Ok(Output::value(json!({ "writes": records })).ids(ids))
}

/// The ids of a list body, for `-q`.
fn list_ids(value: &Value, key: &str) -> Vec<String> {
    value[key]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Run `request` against the server.
///
/// # Errors
///
/// Whatever the client reports; a write that is followed and does not succeed
/// is one of the write-outcome errors.
pub async fn execute(client: &Client, request: Request) -> Result<Output, ClientError> {
    Ok(match request {
        Request::Health => Output::value(to_value(&client.health().await?)),
        Request::Version => {
            let server = client.server_version().await?;
            Output::value(json!({
                "client": env!("CARGO_PKG_VERSION"),
                "server": server,
                "host": client.host().to_string(),
            }))
        }
        Request::CatalogReads => Output::value(to_value(&client.read_catalog().await?)),
        Request::CatalogWrites => Output::value(to_value(&client.write_catalog().await?)),
        Request::CatalogOps => {
            let mut ops: Vec<Value> = OPERATIONS
                .iter()
                .map(|op| {
                    let mut v = to_value(op);
                    v["tool"] = Value::String(op.tool_name());
                    v
                })
                .collect();
            let mut local = to_value(&CATALOG_OPS);
            local["tool"] = Value::String(CATALOG_OPS.tool_name());
            ops.push(local);
            Output::value(json!({
                "operations": ops,
                "excluded_routes": sismatic_client::ops::EXCLUDED_ROUTES
                    .iter()
                    .map(|(route, why)| json!({"route": route, "reason": why}))
                    .collect::<Vec<_>>(),
            }))
        }
        Request::FleetDevices(q) => Output::value(to_value(&client.fleet(&q).await?)),
        Request::FleetGroups(q) => Output::value(to_value(&client.fleet_groups(&q).await?)),
        Request::ReadFields(t, q) => {
            let t = target(client, &t).await?;
            Output::value(to_value(&client.fields(&t, &q).await?))
        }
        Request::ReadField(t, field, q) => {
            let t = target(client, &t).await?;
            Output::value(to_value(&client.field(&t, &field, &q).await?))
        }
        Request::ReadHistory(t, field, q) => {
            let t = target(client, &t).await?;
            Output::value(to_value(&client.history(&t, &field, &q).await?))
        }
        Request::Record(verb, t, how) => {
            let t = target(client, &t).await?;
            let key = how.key.clone();
            let sub = match verb {
                Recording::Start => client.start_recording(&t, key).await?,
                Recording::Stop => client.stop_recording(&t, key).await?,
                Recording::Pause => client.pause_recording(&t, key).await?,
            };
            follow(client, sub, &how).await?
        }
        Request::RecordStatus(t) => {
            let t = target(client, &t).await?;
            Output::value(to_value(&client.desired_recording(&t).await?))
        }
        Request::SetMeta(t, field, value, how) => {
            let t = target(client, &t).await?;
            let sub = client
                .set_metadata(&t, &field, &value, how.key.clone())
                .await?;
            follow(client, sub, &how).await?
        }
        Request::SetSetting(t, field, value, how) => {
            let t = target(client, &t).await?;
            let sub = client
                .set_setting(&t, &field, &value, how.key.clone())
                .await?;
            follow(client, sub, &how).await?
        }
        Request::Reboot(t, how) => {
            let t = target(client, &t).await?;
            let sub = client.reboot(&t, how.key.clone()).await?;
            follow(client, sub, &how).await?
        }
        Request::WriteInspect(id) => {
            let record = client.write(&id).await?;
            Output::value(json!({ "writes": [record] })).ids(vec![id])
        }
        Request::WriteWait(ids, timeout) => {
            let records = client
                .wait_ids(&ids, Wait::timeout(timeout), |_| {})
                .await?;
            Output::value(json!({ "writes": records })).ids(ids)
        }
        Request::WriteHistory(t) => {
            let t = target(client, &t).await?;
            Output::value(to_value(&client.write_history(&t).await?))
        }
        Request::DeviceList => {
            let v = to_value(&client.devices().await?);
            let ids = list_ids(&v, "devices");
            Output::value(v).ids(ids)
        }
        Request::DeviceInspect(id) => Output::value(to_value(&client.device(&id).await?)),
        Request::DeviceAdd(body) => {
            let v = to_value(&client.add_device(body).await?);
            let id = v["id"].as_str().map(str::to_owned).into_iter().collect();
            Output::value(v).ids(id)
        }
        Request::DeviceUpdate(id, body) => {
            Output::value(to_value(&client.replace_device(&id, body).await?))
        }
        Request::DeviceRm(id) => Output::value(to_value(&client.remove_device(&id).await?)),
        Request::GroupList => {
            let v = to_value(&client.groups().await?);
            let ids = list_ids(&v, "groups");
            Output::value(v).ids(ids)
        }
        Request::GroupInspect(id) => Output::value(to_value(&client.group(&id).await?)),
        Request::GroupAdd(body) => {
            let v = to_value(&client.add_group(body).await?);
            let id = v["id"].as_str().map(str::to_owned).into_iter().collect();
            Output::value(v).ids(id)
        }
        Request::GroupUpdate(id, body) => {
            Output::value(to_value(&client.replace_group(&id, body).await?))
        }
        Request::GroupRm(id) => {
            client.remove_group(&id).await?;
            Output::value(json!({ "removed": id }))
        }
        Request::InventoryExport(export) => {
            let text = client.export_inventory(&export).await?;
            Output {
                value: Value::String(text.clone()),
                ids: Vec::new(),
                raw: Some(text),
            }
        }
        Request::InventoryReset => {
            let v = to_value(&client.reset_inventory().await?);
            let ids = list_ids(&v, "devices");
            Output::value(v).ids(ids)
        }
        Request::ConfigShow => Output::value(to_value(&client.config().await?)),
        Request::ConfigPatch(patch) => Output::value(to_value(&client.patch_config(patch).await?)),
        Request::ConfigReload => Output::value(to_value(&client.reload_config().await?)),
    })
}
