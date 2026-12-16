//! The client: one method per route, over one request loop.

use std::time::Duration;

use reqwest::{Method, StatusCode, Url};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sismatic_api_types::{
    Acceptance, ConfigDocument, DeviceDesiredRecordingState, DeviceDetail, DeviceList,
    DeviceSummary, FieldCatalog, FilterQuery, FleetGroupQuery, FleetGroupReads, FleetQuery,
    FleetReads, GroupDesiredRecordingState, GroupFieldState, GroupFieldStateList, GroupHistory,
    GroupList, GroupSummary, GroupWriteList, Health, Read, ReadList, ReadQuery, Removed, WriteList,
    WriteRecord, WritesCatalog,
};

use crate::error::ClientError;
use crate::host::Host;
use crate::target::{PerTarget, Target};
use crate::writes::Submission;

/// The header the write routes read an idempotency key from.
pub const IDEMPOTENCY_KEY: &str = "Idempotency-Key";

/// Where the server publishes its OpenAPI document. Its `info.version` is the
/// server's build version, which is what [`Client::server_version`] reads.
pub const OPENAPI_PATH: &str = "/api-docs/openapi.json";

/// How a [`Client`] is set up. [`Default`] is what `sisctl` uses.
#[derive(Debug, Clone)]
pub struct Options {
    /// Per request, not per call: a call that retries gets this each try.
    pub timeout: Duration,
    /// Total tries for one call, counting the first. See [`Client`] for which
    /// failures are retried.
    pub attempts: u32,
    /// The pause before the second try; doubled for each try after it.
    pub backoff: Duration,
    /// Sent as `User-Agent`.
    pub user_agent: String,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
            attempts: 3,
            backoff: Duration::from_millis(150),
            user_agent: format!("sismatic-client/{}", env!("CARGO_PKG_VERSION")),
        }
    }
}

/// An inventory export, as `GET /v1/inventory/config/export` takes it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Export {
    /// `toml` (the server's default), `yaml` or `json`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub promote_auto_disabled_fields_to_disabled_fields: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub include_secrets: bool,
}

/// A client of one sismatic-server.
///
/// Cheap to clone: clones share one connection pool.
///
/// # Retries
///
/// A call is tried up to [`Options::attempts`] times, and only when trying
/// again cannot do anything twice:
///
/// - a failure to connect is always retried, because the request never left;
/// - a broken connection, a timeout, or a `502`/`503`/`504` is retried for a
///   read, and for a write that carries an `Idempotency-Key` (every write this
///   client sends does), because the server answers a repeated key with the
///   original write instead of performing it again;
/// - anything else — a `4xx`, a `500`, an inventory change — is returned at
///   once.
#[derive(Debug, Clone)]
pub struct Client {
    http: reqwest::Client,
    host: Host,
    base: Url,
    options: Options,
}

/// One request, before it is sent: what the retry rule needs to know.
struct Call<'a> {
    method: Method,
    url: Url,
    query: Option<&'a (dyn erased::Query + Sync)>,
    body: Option<serde_json::Value>,
    idempotency_key: Option<&'a str>,
}

/// `serde::Serialize` is not object safe; this is the one method of it the
/// request loop needs, so a call can hold any query type behind a reference.
mod erased {
    pub trait Query {
        fn apply(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder;
    }
    impl<T: serde::Serialize> Query for T {
        fn apply(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
            req.query(self)
        }
    }
}

impl Client {
    /// A client of the server at `host`, with [`Options::default`].
    ///
    /// # Errors
    ///
    /// [`ClientError::Invalid`] if the HTTP stack cannot be built.
    pub fn new(host: Host) -> Result<Self, ClientError> {
        Self::with_options(host, Options::default())
    }

    /// A client of the server at `host`.
    ///
    /// # Errors
    ///
    /// [`ClientError::Invalid`] if the HTTP stack cannot be built.
    pub fn with_options(host: Host, options: Options) -> Result<Self, ClientError> {
        let builder = reqwest::Client::builder()
            .timeout(options.timeout)
            .user_agent(options.user_agent.clone());
        #[cfg(unix)]
        let builder = match &host {
            Host::Unix(path) => builder.unix_socket(path.as_path()),
            Host::Tcp(_) => builder,
        };
        let http = builder
            .build()
            .map_err(|e| ClientError::Invalid(format!("building the HTTP client: {e}")))?;
        let base = Url::parse(host.base_url())
            .map_err(|e| ClientError::Invalid(format!("{host}: {e}")))?;
        Ok(Self {
            http,
            host,
            base,
            options,
        })
    }

    /// The server this client talks to.
    #[must_use]
    pub fn host(&self) -> &Host {
        &self.host
    }

    /// The URL of `segments`, each percent-encoded on its own, so an id such
    /// as `Hall A` or `a/b` stays one path segment.
    fn url(&self, segments: &[&str]) -> Url {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .expect("an http base URL can take path segments")
            .clear()
            .extend(segments);
        url
    }

    fn call<'a>(&self, method: Method, segments: &[&str]) -> Call<'a> {
        Call {
            method,
            url: self.url(segments),
            query: None,
            body: None,
            idempotency_key: None,
        }
    }

    /// Send `call`, retrying under the rule in the type docs, and return the
    /// status and body of the first answer that is not retried.
    async fn send(&self, call: &Call<'_>) -> Result<(StatusCode, bytes_like::Body), ClientError> {
        let mut attempt = 1;
        loop {
            let mut req = self.http.request(call.method.clone(), call.url.clone());
            if let Some(query) = call.query {
                req = query.apply(req);
            }
            if let Some(body) = &call.body {
                req = req.json(body);
            }
            if let Some(key) = call.idempotency_key {
                req = req.header(IDEMPOTENCY_KEY, key);
            }
            let repeatable = call.method == Method::GET || call.idempotency_key.is_some();
            let last = attempt >= self.options.attempts.max(1);

            match req.send().await {
                Ok(resp) => {
                    let status = resp.status();
                    let retry_status = matches!(
                        status,
                        StatusCode::BAD_GATEWAY
                            | StatusCode::SERVICE_UNAVAILABLE
                            | StatusCode::GATEWAY_TIMEOUT
                    );
                    if retry_status && repeatable && !last {
                        // Drain so the connection can be reused.
                        let _ = resp.bytes().await;
                    } else {
                        let body = resp.bytes().await.map_err(|e| self.transport(&e))?;
                        return Ok((status, bytes_like::Body(body.to_vec())));
                    }
                }
                Err(e) if e.is_connect() => {
                    if last {
                        return Err(ClientError::Unreachable {
                            host: self.host.to_string(),
                            detail: root_cause(&e),
                        });
                    }
                }
                Err(e) => {
                    if !repeatable || last {
                        return Err(self.transport(&e));
                    }
                }
            }
            tokio::time::sleep(self.options.backoff * 2u32.saturating_pow(attempt - 1)).await;
            attempt += 1;
        }
    }

    fn transport(&self, e: &reqwest::Error) -> ClientError {
        ClientError::Transport {
            host: self.host.to_string(),
            detail: root_cause(e),
        }
    }

    /// Send, and decode a `2xx` body as `T`; anything else is an error.
    async fn json<T: DeserializeOwned>(
        &self,
        call: Call<'_>,
        what: &str,
    ) -> Result<T, ClientError> {
        let (status, body) = self.send(&call).await?;
        if !status.is_success() {
            return Err(ClientError::from_body(status.as_u16(), &body.0));
        }
        serde_json::from_slice(&body.0).map_err(|e| ClientError::Decode {
            what: what.to_owned(),
            detail: e.to_string(),
        })
    }

    // ------------------------------------------------------------ service

    /// `GET /health_check`: whether the server is up.
    ///
    /// # Errors
    ///
    /// As any call; a server that is down is [`ClientError::Unreachable`].
    pub async fn health(&self) -> Result<Health, ClientError> {
        let (status, body) = self
            .send(&self.call(Method::GET, &["health_check"]))
            .await?;
        if !status.is_success() {
            return Err(ClientError::from_body(status.as_u16(), &body.0));
        }
        // The route documents no body; read one if it sends one, and take a
        // bare 200 as `ok` otherwise.
        Ok(serde_json::from_slice(&body.0).unwrap_or(Health {
            status: sismatic_api_types::ServiceStatus::Ok,
        }))
    }

    /// The server's build version, from its OpenAPI document's `info.version`.
    ///
    /// # Errors
    ///
    /// As any call, or [`ClientError::Decode`] if the document has no version.
    pub async fn server_version(&self) -> Result<String, ClientError> {
        let doc: serde_json::Value = self
            .json(
                self.call(Method::GET, &["api-docs", "openapi.json"]),
                "OpenAPI document",
            )
            .await?;
        doc.pointer("/info/version")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| ClientError::Decode {
                what: "OpenAPI document".to_owned(),
                detail: "it has no info.version".to_owned(),
            })
    }

    /// Settle whether `id` names a device or a group, by asking the inventory.
    ///
    /// # Errors
    ///
    /// [`ClientError::Api`] with status 404 when it names neither.
    pub async fn resolve(&self, id: &str) -> Result<Target, ClientError> {
        match self.device(id).await {
            Ok(_) => return Ok(Target::device(id)),
            Err(e) if e.is_not_found() => {}
            Err(e) => return Err(e),
        }
        match self.group(id).await {
            Ok(_) => Ok(Target::group(id)),
            Err(e) if e.is_not_found() => Err(ClientError::Api {
                status: 404,
                code: Some(sismatic_api_types::ErrorCode::UnknownDevice),
                rejection: None,
                message: format!("no device or group has the id '{id}'"),
            }),
            Err(e) => Err(e),
        }
    }

    // ------------------------------------------------------------ reads

    /// `GET /v1/reads`: every field the server can read, with aliases.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn read_catalog(&self) -> Result<FieldCatalog, ClientError> {
        self.json(self.call(Method::GET, &["v1", "reads"]), "field catalog")
            .await
    }

    /// `GET /v1/reads/devices`: the latest reads across the fleet.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn fleet(&self, query: &FleetQuery) -> Result<FleetReads, ClientError> {
        let mut call = self.call(Method::GET, &["v1", "reads", "devices"]);
        call.query = Some(query);
        self.json(call, "fleet reads").await
    }

    /// `GET /v1/reads/groups`: each group's fields and whether its members agree.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn fleet_groups(
        &self,
        query: &FleetGroupQuery,
    ) -> Result<FleetGroupReads, ClientError> {
        let mut call = self.call(Method::GET, &["v1", "reads", "groups"]);
        call.query = Some(query);
        self.json(call, "group reads").await
    }

    /// `GET /v1/reads/{devices|groups}/{id}/fields`: the latest read of every
    /// field of one target.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn fields(
        &self,
        target: &Target,
        query: &FilterQuery,
    ) -> Result<PerTarget<ReadList, GroupFieldStateList>, ClientError> {
        let mut call = self.call(
            Method::GET,
            &["v1", "reads", target.space(), target.id(), "fields"],
        );
        call.query = Some(query);
        match target {
            Target::Device(_) => Ok(PerTarget::Device(self.json(call, "reads").await?)),
            Target::Group(_) => Ok(PerTarget::Group(self.json(call, "group reads").await?)),
        }
    }

    /// `GET /v1/reads/{devices|groups}/{id}/fields/{field}`: the latest read
    /// of one field.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn field(
        &self,
        target: &Target,
        field: &str,
        query: &FilterQuery,
    ) -> Result<PerTarget<Read, GroupFieldState>, ClientError> {
        let mut call = self.call(
            Method::GET,
            &["v1", "reads", target.space(), target.id(), "fields", field],
        );
        call.query = Some(query);
        match target {
            Target::Device(_) => Ok(PerTarget::Device(self.json(call, "read").await?)),
            Target::Group(_) => Ok(PerTarget::Group(self.json(call, "group read").await?)),
        }
    }

    /// `GET /v1/reads/{devices|groups}/{id}/fields/{field}/history`.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn history(
        &self,
        target: &Target,
        field: &str,
        query: &ReadQuery,
    ) -> Result<PerTarget<ReadList, GroupHistory>, ClientError> {
        let mut call = self.call(
            Method::GET,
            &[
                "v1",
                "reads",
                target.space(),
                target.id(),
                "fields",
                field,
                "history",
            ],
        );
        call.query = Some(query);
        match target {
            Target::Device(_) => Ok(PerTarget::Device(self.json(call, "history").await?)),
            Target::Group(_) => Ok(PerTarget::Group(self.json(call, "group history").await?)),
        }
    }

    // ------------------------------------------------------------ inventory

    /// `GET /v1/inventory/devices`.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn devices(&self) -> Result<DeviceList, ClientError> {
        self.json(
            self.call(Method::GET, &["v1", "inventory", "devices"]),
            "device list",
        )
        .await
    }

    /// `GET /v1/inventory/devices/{id}`.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn device(&self, id: &str) -> Result<DeviceDetail, ClientError> {
        self.json(
            self.call(Method::GET, &["v1", "inventory", "devices", id]),
            "device",
        )
        .await
    }

    /// `POST /v1/inventory/devices`, with a `DeviceWrite` body.
    ///
    /// The body is taken as JSON rather than as the DTO because the DTO is
    /// deliberately not serializable: it carries a password, and the contract
    /// crate gives it no way to be written back out by accident.
    ///
    /// # Errors
    ///
    /// As any call; [`ClientError::Invalid`] for a body that is not an object.
    pub async fn add_device(&self, body: serde_json::Value) -> Result<DeviceSummary, ClientError> {
        let mut call = self.call(Method::POST, &["v1", "inventory", "devices"]);
        call.body = Some(object(body, "a device")?);
        self.json(call, "device").await
    }

    /// `PUT /v1/inventory/devices/{id}`.
    ///
    /// # Errors
    ///
    /// As [`add_device`](Self::add_device).
    pub async fn replace_device(
        &self,
        id: &str,
        body: serde_json::Value,
    ) -> Result<DeviceSummary, ClientError> {
        let mut call = self.call(Method::PUT, &["v1", "inventory", "devices", id]);
        call.body = Some(object(body, "a device")?);
        self.json(call, "device").await
    }

    /// `DELETE /v1/inventory/devices/{id}`. Cancels the device's queued writes.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn remove_device(&self, id: &str) -> Result<Removed, ClientError> {
        self.json(
            self.call(Method::DELETE, &["v1", "inventory", "devices", id]),
            "removal",
        )
        .await
    }

    /// `GET /v1/inventory/groups`.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn groups(&self) -> Result<GroupList, ClientError> {
        self.json(
            self.call(Method::GET, &["v1", "inventory", "groups"]),
            "group list",
        )
        .await
    }

    /// `GET /v1/inventory/groups/{id}`.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn group(&self, id: &str) -> Result<GroupSummary, ClientError> {
        self.json(
            self.call(Method::GET, &["v1", "inventory", "groups", id]),
            "group",
        )
        .await
    }

    /// `POST /v1/inventory/groups`, with a `GroupWrite` body.
    ///
    /// # Errors
    ///
    /// As [`add_device`](Self::add_device).
    pub async fn add_group(&self, body: serde_json::Value) -> Result<GroupSummary, ClientError> {
        let mut call = self.call(Method::POST, &["v1", "inventory", "groups"]);
        call.body = Some(object(body, "a group")?);
        self.json(call, "group").await
    }

    /// `PUT /v1/inventory/groups/{id}`.
    ///
    /// # Errors
    ///
    /// As [`add_device`](Self::add_device).
    pub async fn replace_group(
        &self,
        id: &str,
        body: serde_json::Value,
    ) -> Result<GroupSummary, ClientError> {
        let mut call = self.call(Method::PUT, &["v1", "inventory", "groups", id]);
        call.body = Some(object(body, "a group")?);
        self.json(call, "group").await
    }

    /// `DELETE /v1/inventory/groups/{id}`. The member devices stay.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn remove_group(&self, id: &str) -> Result<(), ClientError> {
        let (status, body) = self
            .send(&self.call(Method::DELETE, &["v1", "inventory", "groups", id]))
            .await?;
        if status.is_success() {
            Ok(())
        } else {
            Err(ClientError::from_body(status.as_u16(), &body.0))
        }
    }

    /// `GET /v1/inventory/config/export`: the running inventory as a file.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn export_inventory(&self, export: &Export) -> Result<String, ClientError> {
        let mut call = self.call(Method::GET, &["v1", "inventory", "config", "export"]);
        call.query = Some(export);
        let (status, body) = self.send(&call).await?;
        if !status.is_success() {
            return Err(ClientError::from_body(status.as_u16(), &body.0));
        }
        String::from_utf8(body.0).map_err(|e| ClientError::Decode {
            what: "inventory export".to_owned(),
            detail: e.to_string(),
        })
    }

    /// `POST /v1/inventory/config/reset`: drop runtime inventory changes and go
    /// back to the devices file.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn reset_inventory(&self) -> Result<DeviceList, ClientError> {
        self.json(
            self.call(Method::POST, &["v1", "inventory", "config", "reset"]),
            "device list",
        )
        .await
    }

    // ------------------------------------------------------------ config

    /// `GET /v1/config`.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn config(&self) -> Result<ConfigDocument, ClientError> {
        self.json(self.call(Method::GET, &["v1", "config"]), "config")
            .await
    }

    /// `PATCH /v1/config`, with a `ConfigPatch` body.
    ///
    /// # Errors
    ///
    /// As [`add_device`](Self::add_device).
    pub async fn patch_config(
        &self,
        patch: serde_json::Value,
    ) -> Result<ConfigDocument, ClientError> {
        let mut call = self.call(Method::PATCH, &["v1", "config"]);
        call.body = Some(object(patch, "a config patch")?);
        self.json(call, "config").await
    }

    /// `POST /v1/config/reload`: read the config file again.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn reload_config(&self) -> Result<ConfigDocument, ClientError> {
        self.json(
            self.call(Method::POST, &["v1", "config", "reload"]),
            "config",
        )
        .await
    }

    // ------------------------------------------------------------ writes

    /// `GET /v1/writes`: the commands, metadata and settings the server can write.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn write_catalog(&self) -> Result<WritesCatalog, ClientError> {
        self.json(self.call(Method::GET, &["v1", "writes"]), "writes catalog")
            .await
    }

    async fn submit(
        &self,
        method: Method,
        target: &Target,
        tail: &[&str],
        body: Option<serde_json::Value>,
        key: Option<String>,
    ) -> Result<Submission, ClientError> {
        let key = key.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let mut segments = vec!["v1", "writes", target.space(), target.id()];
        segments.extend_from_slice(tail);
        let mut call = self.call(method, &segments);
        call.body = body;
        call.idempotency_key = Some(&key);
        let acceptance: Acceptance = self.json(call, "acceptance").await?;
        Ok(Submission {
            target: target.clone(),
            idempotency_key: key,
            acceptance,
        })
    }

    /// `POST …/recording/start`. `key` is the idempotency key; `None` mints one.
    ///
    /// # Errors
    ///
    /// As any call; a refusal by an admission rule is a `409` whose
    /// [`Rejection`](sismatic_api_types::Rejection) says which.
    pub async fn start_recording(
        &self,
        target: &Target,
        key: Option<String>,
    ) -> Result<Submission, ClientError> {
        self.submit(Method::POST, target, &["recording", "start"], None, key)
            .await
    }

    /// `POST …/recording/stop`.
    ///
    /// # Errors
    ///
    /// As [`start_recording`](Self::start_recording).
    pub async fn stop_recording(
        &self,
        target: &Target,
        key: Option<String>,
    ) -> Result<Submission, ClientError> {
        self.submit(Method::POST, target, &["recording", "stop"], None, key)
            .await
    }

    /// `POST …/recording/pause`.
    ///
    /// # Errors
    ///
    /// As [`start_recording`](Self::start_recording).
    pub async fn pause_recording(
        &self,
        target: &Target,
        key: Option<String>,
    ) -> Result<Submission, ClientError> {
        self.submit(Method::POST, target, &["recording", "pause"], None, key)
            .await
    }

    /// `POST …/reboot`. Refused while the target is recording.
    ///
    /// # Errors
    ///
    /// As [`start_recording`](Self::start_recording).
    pub async fn reboot(
        &self,
        target: &Target,
        key: Option<String>,
    ) -> Result<Submission, ClientError> {
        self.submit(Method::POST, target, &["reboot"], None, key)
            .await
    }

    /// `PUT …/metadata/{field}`. Refused while the target is recording.
    ///
    /// # Errors
    ///
    /// As [`start_recording`](Self::start_recording).
    pub async fn set_metadata(
        &self,
        target: &Target,
        field: &str,
        value: &str,
        key: Option<String>,
    ) -> Result<Submission, ClientError> {
        self.submit(
            Method::PUT,
            target,
            &["metadata", field],
            Some(serde_json::json!({ "value": value })),
            key,
        )
        .await
    }

    /// `PUT …/settings/{field}`.
    ///
    /// # Errors
    ///
    /// As [`start_recording`](Self::start_recording).
    pub async fn set_setting(
        &self,
        target: &Target,
        field: &str,
        value: &str,
        key: Option<String>,
    ) -> Result<Submission, ClientError> {
        self.submit(
            Method::PUT,
            target,
            &["settings", field],
            Some(serde_json::json!({ "value": value })),
            key,
        )
        .await
    }

    /// `GET /v1/writes/{id}`: one write and where it has got to.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn write(&self, id: &str) -> Result<WriteRecord, ClientError> {
        self.json(self.call(Method::GET, &["v1", "writes", id]), "write")
            .await
    }

    /// `GET …/recording`: the recording state the write side has accepted.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn desired_recording(
        &self,
        target: &Target,
    ) -> Result<PerTarget<DeviceDesiredRecordingState, GroupDesiredRecordingState>, ClientError>
    {
        let call = self.call(
            Method::GET,
            &["v1", "writes", target.space(), target.id(), "recording"],
        );
        match target {
            Target::Device(_) => Ok(PerTarget::Device(self.json(call, "recording state").await?)),
            Target::Group(_) => Ok(PerTarget::Group(self.json(call, "recording state").await?)),
        }
    }

    /// `GET …/history`: a target's writes, newest first.
    ///
    /// # Errors
    ///
    /// As any call.
    pub async fn write_history(
        &self,
        target: &Target,
    ) -> Result<PerTarget<WriteList, GroupWriteList>, ClientError> {
        let call = self.call(
            Method::GET,
            &["v1", "writes", target.space(), target.id(), "history"],
        );
        match target {
            Target::Device(_) => Ok(PerTarget::Device(self.json(call, "write history").await?)),
            Target::Group(_) => Ok(PerTarget::Group(self.json(call, "write history").await?)),
        }
    }
}

fn object(body: serde_json::Value, what: &str) -> Result<serde_json::Value, ClientError> {
    if body.is_object() {
        Ok(body)
    } else {
        Err(ClientError::Invalid(format!(
            "{what} must be a JSON object (a mapping in YAML or a table in TOML)"
        )))
    }
}

/// The innermost error's text: reqwest wraps the OS error that says *why*
/// (connection refused, no such file) several layers down.
fn root_cause(e: &reqwest::Error) -> String {
    let mut source: &dyn std::error::Error = e;
    while let Some(next) = source.source() {
        source = next;
    }
    source.to_string()
}

/// A response body, owned.
mod bytes_like {
    pub struct Body(pub Vec<u8>);
}
