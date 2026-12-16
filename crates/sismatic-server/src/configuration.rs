//! Server configuration: the process-level knobs (where the devices file lives,
//! how often to poll, where to listen), kept distinct from the *device* config
//! that `sismatic-core` owns.

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use config::ConfigError;
use serde::Deserialize;
use serde::de::{self, MapAccess, value::MapAccessDeserializer};
use sismatic_api_types::config::{
    ConfigDocument, ConfigPatch, FieldSettings, HttpSettings, RelayPatch, RelaySettings,
    StorePatch, StoreSettings, SyncPatch, SyncSettings,
};
use sismatic_core::protocol::instructions::query::Query;
use utoipa::openapi::schema::{ObjectBuilder, SchemaType, Type};
use utoipa::openapi::{RefOr, Schema};
use utoipa::{PartialSchema, ToSchema};

use crate::lifecycle::{FOREVER, Retention};
use crate::schema;
use crate::units;

/// Default devices config path relative to the configuration file.
const DEFAULT_DEVICES_CONFIG_PATH: &str = "inventory.toml";
const DEFAULT_INTERVAL_SECS: u64 = 30;
const DEFAULT_FIELDS: &[&str] = &["*"];
/// The `sync.fields` entry standing for every field core can query. Canonical
/// query names are `UPPER_SNAKE`, so this can never collide with one.
const ALL_FIELDS: &str = "*";
const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 8080;

const DEFAULT_INTENT_RELAY_POLL_MS: u64 = 250;
const DEFAULT_MAX_ATTEMPTS: u32 = 3;

/// How far back the store keeps history when `[store]` says nothing.
///
/// A day, and deliberately short. The number that matters is not this one but
/// the product of it with the poll schedule and the fleet size: a `'*'` wildcard
/// at 300s is roughly nine thousand reads per device per day, so a fifty-device
/// installation writes something like half a gigabyte a week. A default measured
/// in weeks would therefore be a default that fills a small server, and it would
/// do it to the deployments that never opened this file — which are exactly the
/// ones with nobody watching. A day is enough history for the question this
/// store is actually asked ("what has this recorder been doing today"), and an
/// installation that wants more says so.
const DEFAULT_RETAIN_SECS: u64 = 24 * 60 * 60;

/// How often the sweeper looks for expired reads when `[store]` says nothing.
///
/// Five minutes. The interval decides how far *past* the retention window an
/// expired read can linger, so it trades a little slack in the window against
/// wake-ups; five minutes against a window of a day is under half a percent of
/// overshoot, and costs twelve passes an hour over a structure the poll loops
/// are touching thousands of times in the same period.
const DEFAULT_CLEANUP_INTERVAL_SECS: u64 = 5 * 60;

/// The store's byte budget when `[store]` says nothing.
///
/// 256 MiB — the setting that makes this adapter safe to ship. Before it, an
/// unattended server's memory use was a function of its uptime, which is the
/// property that kept the in-memory store a development story. It is a *cap*,
/// not a reservation: nothing allocates it up front, and a small installation
/// will never approach it.
///
/// Bounded by default rather than unbounded, and that is a behaviour change for
/// an existing deployment: a server that has been quietly growing past this now
/// discards its oldest history instead. That is the change being asked for. An
/// installation that genuinely wants the old behaviour writes
/// `max_memory: unlimited` and owns the consequence.
const DEFAULT_MAX_MEMORY_BYTES: u64 = 256 * 1024 * 1024;

// `pub(crate)` rather than private: `crate::schema` derives every variable
// name from these same three, so the surface it reports and the surface this
// source parses cannot spell the rule differently.
pub(crate) const ENV_PREFIX: &str = "SISMATIC_SERVER";
pub(crate) const ENV_SEPARATOR: &str = "__";
pub(crate) const ENV_LIST_SEPARATOR: &str = ",";
/// The key [`CONFIG_PATH_ENV`] collapses to once the prefix is stripped, and so
/// the one [`env_source`] must drop before the document is deserialized.
const ENV_CONFIG_PATH_KEY: &str = "config";

/// The variable naming which config file to read.
///
/// Public because the composition root has to answer it *before* there is a
/// config to resolve, and it must spell the name identically to the source
/// that excludes it. `env_var_names_agree` below pins the two together.
pub const CONFIG_PATH_ENV: &str = "SISMATIC_SERVER__CONFIG";

/// Read a server config file, merge the environment over it, and resolve the
/// result.
///
/// The format is inferred from the extension by the `config` crate, and
/// relative paths — whichever layer wrote them — are anchored to the file's own
/// directory.
pub fn get_configuration(path: impl AsRef<Path>) -> Result<ServerConfig, LoadError> {
    get_configuration_with_env(path, env_source())
}

/// [`get_configuration`] using an explicit process environment source.
///
/// The abstraction seam exists to enable testing of the process environment input:
/// `std::env::set_var` is `unsafe` in edition 2024 precisely because cargo runs tests on threads
/// that share one environment. Passing `env_source().source(Some(vars))` resolves against a literal
/// map instead, so a test states the variables it means and no other test can see them.
pub fn get_configuration_with_env(
    path: impl AsRef<Path>,
    env: EnvSource,
) -> Result<ServerConfig, LoadError> {
    // Principle: functional core, imperative shell: `raw_config` does the I/O and
    // `resolve_config` is pure, so resolution is tested without files or a process environment.
    let path = path.as_ref();
    Ok(resolve_config(
        base_dir(path),
        raw_config(config::File::from(path), env)?,
    ))
}

/// How the intent relay drains the write outbox.
///
/// `poll_ms` is a floor on how long an accepted write waits before a device
/// hears about it, so it trades idle wake-ups against apparent latency. 250 ms
/// is below the threshold at which an operator pressing "start" perceives a
/// delay, and costs four wake-ups per device per second.
///
/// `max_attempts` counts total tries, not retries: `1` means a write that
/// fails once is failed for good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntentRelayConfig {
    pub poll: Duration,
    pub max_attempts: u32,
}

/// The environment as a config source: every key of [`RawServerConfig`],
/// addressable as `SISMATIC_SERVER__` + its path.
pub fn env_source() -> EnvSource {
    // Think: `ignore_empty` reads `VAR=` as unset, and `try_parsing` is on because it alone
    // enables `list_separator`.
    EnvSource(with_list_keys(
        config::Environment::with_prefix(ENV_PREFIX)
            // separator of namespace prefix from the variable name
            .separator(ENV_SEPARATOR)
            // An unset shell variable expands to the empty string, and a systemd
            // unit writes one for `Environment=SISMATIC_SERVER__HTTP__HOST=`.
            // Neither is a request for an empty host, so both read as "not set".
            .ignore_empty(true)
            // Environment values are all strings. `try_parsing` applies types to the ones that are
            // obviously numbers, and — the reason it is not optional here — it is what gates
            // `list_separator` at all.
            .try_parsing(true)
            .list_separator(ENV_LIST_SEPARATOR),
    ))
}

/// Register every list-valued key, so the environment splits it on
/// [`ENV_LIST_SEPARATOR`].
///
/// `config` splits a variable only at keys named here, so this list used to be
/// two literals — `sync.fields` and `defaults.fields` — correct on the day they
/// were written and checked by nothing afterwards. A third `Vec`-typed key
/// would simply not be in it, and the failure is quiet: the variable is still
/// accepted and still reaches the right field, it just stops being a list.
///
/// So the list is no longer stated. [`schema::list_keys`] reads it off the
/// types of `RawServerConfig`'s own fields — a `Vec<_>` is an array, and every
/// array-shaped leaf is a list key — which makes "this key is a list" a single
/// fact about the struct rather than two facts that have to agree.
fn with_list_keys(env: config::Environment) -> config::Environment {
    schema::list_keys()
        .iter()
        .fold(env, |env, key| env.with_list_parse_key(key))
}

/// The `SISMATIC_SERVER__` environment, restricted to the keys that are part of
/// the config document. Enables us to simulate the process environment in tests.
#[derive(Debug, Clone)]
pub struct EnvSource(config::Environment);

impl EnvSource {
    /// Read `source` instead of the process's environment, prefix filtering and
    /// all. The seam tests use — see [`get_configuration_with_env`].
    #[must_use]
    pub fn source(self, source: Option<config::Map<String, String>>) -> Self {
        Self(self.0.source(source))
    }
}

impl config::Source for EnvSource {
    fn clone_into_box(&self) -> Box<dyn config::Source + Send + Sync> {
        Box::new(self.clone())
    }

    fn collect(&self) -> Result<config::Map<String, config::Value>, ConfigError> {
        let mut keys = self.0.collect()?;
        keys.remove(ENV_CONFIG_PATH_KEY);
        // The version describes the file's layout, and the environment has no
        // layout: `SISMATIC_SERVER__SCHEMA_VERSION` would let a variable vouch
        // for a document it never saw. So it is not a variable at all.
        keys.remove(SCHEMA_VERSION_KEY);
        Ok(keys)
    }
}

/// Merge the two writers of the in-memory config document into one parsed
/// [`RawServerConfig`]. Order is the precedence: the environment is added last,
/// so it wins at any key it names and is silent at every key it does not.
///
/// Generic over the file source so the unit tests below can feed config *text*
/// through exactly this path.
fn raw_config(
    file: impl config::Source + Send + Sync + 'static,
    env: EnvSource,
) -> Result<RawServerConfig, LoadError> {
    // Principle: layered configuration (12-factor): the file is added first and the
    // environment second, so an environment variable overrides the same key in the file.
    let merged = config::Config::builder()
        // Abstracts support for multiple server config file formats
        .add_source(file)
        .add_source(env)
        .build()?;
    // The version first, on its own. It decides what every other key means, and
    // a file from another layout should be told so — not that its first
    // unfamiliar key is unknown, which is what deserializing it whole would say.
    check_version(&merged)?;
    Ok(merged.try_deserialize()?)
}

/// Refuse a document that does not state [`SCHEMA_VERSION`].
fn check_version(merged: &config::Config) -> Result<(), LoadError> {
    // Think: `NotFound` is the pre-v2 layout, which had no version key; any other
    // value is compared as text so `two` and `2.0` are reported as written.
    match merged.get::<config::Value>(SCHEMA_VERSION_KEY) {
        Err(ConfigError::NotFound(_)) => Err(LoadError::Version { found: None }),
        Err(other) => Err(other.into()),
        Ok(value) => match value.clone().into_uint() {
            Ok(n) if n == u64::from(SCHEMA_VERSION) => Ok(()),
            _ => Err(LoadError::Version {
                found: Some(value.to_string()),
            }),
        },
    }
}

/// Resolve a given path's parent path segment if given in path literal.
fn base_dir(config_path: &Path) -> &Path {
    config_path.parent().unwrap_or_else(|| Path::new(""))
}

/// Fold the built-in defaults into a fully-resolved config.
pub fn resolve_config(base: &Path, raw: RawServerConfig) -> ServerConfig {
    // Principle: precedence in one place: each key reads its own section, then the built-in
    // constant. There is no layer between the two.
    let intent_relay = raw.intent_relay.unwrap_or_default();
    let sync = raw.sync.unwrap_or_default();
    let http = raw.http.unwrap_or_default();
    let store = raw.store.unwrap_or_default();

    // Both paths anchored to the config file's directory, for the reason the
    // module docs give: a relative path in a document belongs to that document,
    // not to whatever directory the process happens to have been started from.
    let raw_inventory = raw.inventory.unwrap_or_default();
    let inventory = InventoryConfig {
        config_path: base.join(
            raw_inventory
                .config_path
                .unwrap_or_else(|| PathBuf::from(DEFAULT_DEVICES_CONFIG_PATH)),
        ),
        runtime_config_path: raw_inventory
            .runtime_config_path
            .map(|path| base.join(path)),
    };

    let default_interval = handle_interval(sync.interval_secs.unwrap_or(DEFAULT_INTERVAL_SECS));

    let fields = resolve_fields(
        sync.fields
            .unwrap_or_else(|| DEFAULT_FIELDS.iter().map(|f| RawField::named(f)).collect()),
        default_interval,
    );

    let host = http.host.unwrap_or_else(|| DEFAULT_HOST.to_owned());
    let port = http.port.unwrap_or(DEFAULT_PORT);
    // An empty string reads as unset, as an empty host does: an env layer that
    // exports `SISMATIC_SERVER__HTTP__SOCKET=` asks for no socket, not for a
    // socket at the empty path.
    let socket = http
        .socket
        .filter(|path| !path.trim().is_empty())
        .map(|path| base.join(path));

    ServerConfig {
        inventory,
        intent_relay: IntentRelayConfig {
            poll: handle_poll(intent_relay.poll_ms.unwrap_or(DEFAULT_INTENT_RELAY_POLL_MS)),
            max_attempts: effective_attempts(
                intent_relay.max_attempts.unwrap_or(DEFAULT_MAX_ATTEMPTS),
            ),
        },
        sync: SyncConfig {
            default_interval,
            fields,
        },
        store: StoreConfig {
            retain: store
                .retain
                .unwrap_or(Retention::Age(Duration::from_secs(DEFAULT_RETAIN_SECS))),
            cleanup: handle_cleanup(store.cleanup_interval.map_or(
                Duration::from_secs(DEFAULT_CLEANUP_INTERVAL_SECS),
                |every| every.0,
            )),
            max_memory: handle_budget(
                store
                    .max_memory
                    .map_or(DEFAULT_MAX_MEMORY_BYTES, |bytes| bytes.0),
            ),
            cleanup_on_remove: store.cleanup_on_remove.unwrap_or(false),
        },
        http: HttpConfig { host, port, socket },
    }
}

/// Decode the `store.cleanup_interval` sentinel: a zero delay is *never*,
/// anything else is a sweep schedule.
///
/// Distinct from [`handle_interval`] rather than reusing it, because the value
/// arrives as a `Duration` rather than a whole number of seconds:
/// `cleanup_interval: 500ms` is expressible, and truncating it to seconds would
/// read a real — if ill-advised — interval as the disable sentinel.
fn handle_cleanup(every: Duration) -> Option<Duration> {
    (!every.is_zero()).then_some(every)
}

/// Decode the `store.max_memory` sentinel: `0` is *unbounded*, anything else is
/// a cap.
///
/// The same shape [`handle_interval`] gives a delay, and the same reason for
/// spelling it out here rather than at the type: `Option<u64>` is what the store
/// takes, and "no cap" has to be distinguishable from "a cap of nothing" by the
/// time it gets there. The word `unlimited` decodes to `0` at the serde layer,
/// so both spellings arrive here as one.
fn handle_budget(bytes: u64) -> Option<u64> {
    (bytes > 0).then_some(bytes)
}

/// Decode `intent_relay.poll_ms`.
///
/// `0` is *not* the "never" sentinel it is under `sync` — a relay that never
/// looks at its queue accepts writes and performs none of them, which is a
/// deployment nobody means to write. It is read as "as fast as possible"
/// instead, which is one millisecond: `tokio::time::interval` panics on a zero
/// period, so the floor keeps a plausible-looking config from taking the
/// process down at startup.
fn handle_poll(ms: u64) -> Duration {
    Duration::from_millis(ms.max(1))
}

/// Decode `intent_relay.max_attempts`, which has no sentinel and one floor.
///
/// `0` reads as `1`, because "try it zero times" is not a thing a caller can
/// mean and the outbox reads it that way regardless — see
/// `MemoryOutbox::with_max_attempts`. Resolved *here* rather than left to the
/// adapter so that the figure the config reports is the figure in force:
/// `GET /v1/config` answers from this, and a document saying `0` beside an
/// outbox doing `1` is a config that lies about the running system.
fn effective_attempts(attempts: u32) -> u32 {
    attempts.max(1)
}

/// Decode the `interval_secs` sentinel: `0` is *never*, anything else is a
/// delay. The one place in the server that knows `0` is special — mirrors
/// core's `sis_keepalive_secs` / `eager_retry_secs`.
fn handle_interval(secs: u64) -> Option<Duration> {
    (secs > 0).then(|| Duration::from_secs(secs))
}

/// Normalize the vector of FieldConfigs. Expand `"*"` and fold per-field overrides into one
/// ordered, duplicate-free schedule.
///
/// Two passes, because the wildcard has to honor an override that appears
/// *after* it: the first pass settles what
/// each explicitly-named field resolves to, and only then does the second pass
/// lay fields out in order, expanding the wildcard into whatever it did not
/// claim. Doing it in one pass would make the result depend on where in the list
/// the `"*"` happens to sit.
fn resolve_fields(raw: Vec<RawField>, default_interval: Option<Duration>) -> Vec<FieldConfig> {
    // Think: canonicalize every name first, so two spellings of one field collapse into one
    // entry before duplicates are suppressed.
    // Pass 0: every name in the spelling the rest of the system uses. `core`
    // accepts a field case-insensitively, reads `-` as `_`, and carries genuine
    // synonyms — `STREAM_NAME_1` for `STREAM_1_NAME` — so without this the
    // duplicate-suppression below compares two spellings of one field and finds
    // them different, and a config naming both polls one register twice on every
    // device. It is also what makes the schedule `GET /v1/config` reports the
    // one `GET /v1/reads` publishes.
    //
    // A name that resolves to nothing is left exactly as written: this function
    // is infallible and has no way to report, and the poll loop that refuses to
    // start for it says so naming the text the operator actually typed. The
    // *API* path does report it — see `patched_sync` — because there is someone
    // waiting for that answer.
    let raw: Vec<RawField> = raw
        .into_iter()
        .map(|field| RawField {
            name: canonical_name(&field.name),
            interval_secs: field.interval_secs,
        })
        .collect();

    // Pass 1: every explicitly-named field, last mentioned wins.
    let mut explicit: Vec<(&str, Option<Duration>)> = Vec::new();
    // collect all explicitly-named fields
    for field in raw.iter().filter(|f| !f.is_wildcard()) {
        let resolved = field
            .interval_secs
            .map_or(default_interval, handle_interval);
        match explicit.iter_mut().find(|(name, _)| *name == field.name) {
            Some(entry) => entry.1 = resolved,
            None => explicit.push((&field.name, resolved)),
        }
    }
    let explicit_interval = |name: &str| {
        explicit
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, resolved)| *resolved)
    };

    // Pass 2: lay them out in the order the config first mentions them, the
    // wildcard mentioning the whole catalog at the position it appears in.
    let mut fields: Vec<FieldConfig> = Vec::new();
    let mut push = |name: &str, resolved| {
        if !fields.iter().any(|f: &FieldConfig| f.name == name) {
            fields.push(FieldConfig {
                name: name.to_owned(),
                interval: resolved,
            });
        }
    };
    for field in &raw {
        if field.is_wildcard() {
            // A wildcard may pin the interval it fills with; otherwise it fills
            // with whatever the layers below resolved to.
            let fill = field
                .interval_secs
                .map_or(default_interval, handle_interval);
            for query in Query::ALL {
                push(
                    query.name(),
                    explicit_interval(query.name()).unwrap_or(fill),
                );
            }
        } else {
            // Pass 1 recorded every non-wildcard entry, so this always hits;
            // falling back to the default keeps the function total regardless.
            push(
                &field.name,
                explicit_interval(&field.name).unwrap_or(default_interval),
            );
        }
    }
    fields
}

/// The canonical spelling of a field name, or the name unchanged if it is not
/// one core can query.
///
/// The wildcard is not a field and is left alone, which is what keeps
/// [`RawField::is_wildcard`] working on the way out of [`resolve_fields`]'s
/// first pass.
fn canonical_name(name: &str) -> String {
    // Think: a name `Query` does not know is returned as written, so the poll loop that refuses
    // it reports the text the operator typed.
    if name == ALL_FIELDS {
        return name.to_owned();
    }
    Query::from_str(name).map_or_else(|_| name.to_owned(), |query| query.name().to_owned())
}

/// The server config document as written: the file, with the environment
/// merged over it.
///
/// `schema_version` is the one required key. Every section is optional, and so
/// is every key inside one: a document states only what it changes, and
/// everything else resolves to the built-in default in [`resolve_config`].
/// `deny_unknown_fields` turns a typo into an error at startup instead of a
/// silently ignored setting.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RawServerConfig {
    /// The layout of this document. `2` is the only one this build reads.
    pub schema_version: SchemaVersion,
    /// How accepted writes are drained onto devices.
    pub intent_relay: Option<RawIntentRelay>,
    /// What is polled, and how often.
    pub sync: Option<RawSync>,
    /// Where the fleet comes from, and where runtime changes to it go.
    pub inventory: Option<RawInventory>,
    /// How much recorded history is kept, and how it is bounded.
    pub store: Option<RawStore>,
    /// The socket to listen on.
    pub http: Option<RawHttp>,
}

/// The `schema_version` this build reads, and the only one: [`SCHEMA_VERSION`].
///
/// Version 1 is the layout from before the key existed. It had a `defaults`
/// table that repeated four keys of `sync` and `http` as fallbacks; version 2
/// has each key in exactly one place. A file without the key is refused rather
/// than read as version 1, so a deployment learns about the change at startup
/// instead of by a `defaults` it wrote being silently ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchemaVersion;

/// The layout of the server config document this build reads.
pub const SCHEMA_VERSION: u32 = 2;

/// The document key [`SCHEMA_VERSION`] is stated at.
const SCHEMA_VERSION_KEY: &str = "schema_version";

impl<'de> Deserialize<'de> for SchemaVersion {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Think: `raw_config` already refused any other version with a better message; this
        // keeps the type honest for a caller that deserializes without it.
        let found = u32::deserialize(deserializer)?;
        if found == SCHEMA_VERSION {
            Ok(SchemaVersion)
        } else {
            Err(de::Error::custom(unsupported_version(Some(
                &found.to_string(),
            ))))
        }
    }
}

impl PartialSchema for SchemaVersion {
    fn schema() -> RefOr<Schema> {
        ObjectBuilder::new()
            .schema_type(SchemaType::Type(Type::Integer))
            .enum_values(Some([SCHEMA_VERSION]))
            .into()
    }
}

impl ToSchema for SchemaVersion {}

/// What reading a server config document can fail with.
///
/// Two cases because a caller treats them differently: a version this build
/// does not read is the operator's to fix by editing the file, and `POST
/// /v1/config/reload` answers it with a code of its own; everything else is
/// whatever the `config` crate made of the document.
#[derive(Debug)]
pub enum LoadError {
    /// The document states no `schema_version`, or one other than
    /// [`SCHEMA_VERSION`]. `found` is the value as written.
    Version { found: Option<String> },
    /// A missing file, a malformed one, an unknown key, a bad value.
    Config(ConfigError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Version { found } => f.write_str(&unsupported_version(found.as_deref())),
            LoadError::Config(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LoadError::Version { .. } => None,
            LoadError::Config(err) => Some(err),
        }
    }
}

impl From<ConfigError> for LoadError {
    fn from(err: ConfigError) -> Self {
        LoadError::Config(err)
    }
}

/// The refusal for a document at the wrong version, saying what to change.
fn unsupported_version(found: Option<&str>) -> String {
    match found {
        None => format!(
            "the server config states no `schema_version`; this build reads \
             `schema_version: {SCHEMA_VERSION}`. A file without one is the older layout: \
             add the key, and move anything under `defaults` into its own section \
             (`defaults.interval_secs` and `defaults.fields` into `sync`, \
             `defaults.host` and `defaults.port` into `http`)"
        ),
        Some(found) => format!(
            "the server config states `schema_version: {found}`, and this build reads \
             only `schema_version: {SCHEMA_VERSION}`"
        ),
    }
}

/// The `intent_relay` section as written.
///
/// A section of its own: the two numbers only mean anything together with the
/// relay.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RawIntentRelay {
    /// How long an accepted write may wait before a device hears about it. A
    /// floor, so it trades idle wake-ups against apparent latency.
    pub poll_ms: Option<u64>,
    /// Total tries per write, not retries: `1` means a write that fails once is
    /// failed for good.
    pub max_attempts: Option<u32>,
}

/// The `inventory` section as written: where the fleet comes from, and where
/// runtime changes to it go.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RawInventory {
    /// The inventory file the fleet is read from, relative to this file's
    /// directory. Absent means `inventory.toml`.
    // `value_type` because `utoipa` has no schema for `PathBuf`, and the honest
    // one is `String`: a path arrives here as text either way. A `//` comment
    // rather than a doc one on purpose — `crate::schema` publishes doc comments
    // as the operator-facing description of each variable, and this is a note
    // to the next maintainer, not to them.
    #[schema(value_type = Option<String>)]
    pub config_path: Option<PathBuf>,
    /// Where to persist runtime changes to the device set. Absent means nowhere,
    /// which leaves [`config_path`](Self::config_path) authoritative.
    #[schema(value_type = Option<String>)]
    pub runtime_config_path: Option<PathBuf>,
}

/// How the fleet may be changed while the process runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InventoryConfig {
    /// The devices file this server's fleet is read from, resolved against the
    /// server config's directory.
    pub config_path: PathBuf,
    /// Where runtime changes to the device set are written, or `None` to keep
    /// them in memory only.
    ///
    /// **Unset by default, and that default is load-bearing.** With nothing
    /// persisted the devices file is unambiguously authoritative: a restart
    /// returns to exactly what it says, and there is no second source of truth.
    ///
    /// Setting it makes the state file win at startup, which is the point — a
    /// fleet edited through the API survives a restart — and also the hazard.
    /// The failure it invites is silent: an operator edits the devices file,
    /// restarts, and nothing changes, because a state file they had forgotten
    /// about is shadowing it. The server says so at `warn!` on every startup
    /// that loads from state, and `POST /v1/inventory/reset` is how the file is
    /// made authoritative again.
    ///
    /// The file carries credentials, necessarily: it exists to be loadable, and
    /// a device this process cannot authenticate to is one it cannot poll. The
    /// path and its mode are the deployment's to choose accordingly.
    pub runtime_config_path: Option<PathBuf>,
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RawSync {
    /// The interval every entry of `fields` inherits unless it pins its own.
    pub interval_secs: Option<u64>,
    /// What to poll: a field name per entry, or a table pinning that field's
    /// own interval. `*` stands for every field core can query.
    pub fields: Option<Vec<RawField>>,
}

/// The `store` section as written — the store's lifecycle, in the two units it
/// is actually bounded in.
///
/// A section of its own for the same reason `intent_relay` is one: the three
/// settings only mean anything together, and nothing else in the document would
/// inherit them.
///
/// The values carry their own units — `30d`, `512MiB` — where the rest of the
/// document puts the unit in the key. See [`crate::units`] for why the
/// two conventions coexist, and note that a bare integer still works at every
/// key here, read as seconds and as bytes respectively.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RawStore {
    /// The oldest read to keep: a rolling window (`30d`, `2 weeks`,
    /// `1h 30min`), a fixed floor (`2026-01-01T00:00:00Z`, `2026-01-01`), or
    /// `forever`.
    pub retain: Option<Retention>,
    /// How often to delete what `retain` has put out of scope. `0` or `never`
    /// starts no sweeper at all.
    pub cleanup_interval: Option<RawDuration>,
    /// The store's byte budget (`512MiB`, `2GB`, a plain number of bytes), or
    /// `unlimited`.
    ///
    /// Enforced continuously on the write path rather than at each sweep, so it
    /// holds between cleanups, which is what makes it a cap rather than an
    /// average.
    // See `sismatic_store::lifecycle` for the enforcement.
    pub max_memory: Option<RawBytes>,
    /// Whether removing a device drops its recorded reads. Absent means `false`,
    /// which keeps the history of a device removed by mistake.
    // See `StoreConfig::cleanup_on_remove` for the reasoning.
    pub cleanup_on_remove: Option<bool>,
}

/// A duration as written: `1h 30min`, `5min`, or a bare number of seconds.
///
/// A newtype rather than a `String` field parsed during resolution, because
/// [`resolve_config`] is infallible and should stay that way: a bad duration is
/// a malformed *document*, so it belongs with the unknown-key errors that
/// `deny_unknown_fields` produces, reported by the same load and naming the same
/// key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawDuration(pub Duration);

/// A byte size as written: `512MiB`, `2GB`, `unlimited`, or a bare number of
/// bytes. `unlimited` decodes to `0`, the sentinel [`handle_budget`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawBytes(pub u64);

/// The word that switches the sweeper off, alongside the `0` every other delay
/// in this document uses.
const NEVER: &str = "never";

/// The word that removes the cap, alongside `0`.
const UNLIMITED: &str = "unlimited";

/// Hand-written for the reason [`RawField`]'s is: the error an operator gets
/// has to name their text and the forms that would have worked, which a derived
/// or untagged impl cannot do.
///
/// Both integer visitors are required, not decorative. `config`'s
/// `try_parsing(true)` — which [`env_source`] needs for `list_separator` to work
/// at all — converts `SISMATIC_SERVER__STORE__CLEANUP_INTERVAL=300` into an
/// integer before this is reached, so a string-only visitor would make every
/// numeric spelling unreachable from the environment.
/// A leaf that accepts more than one spelling, as a schema.
///
/// The shared half of the four hand-written [`PartialSchema`] impls below. Each
/// of those types hand-writes `Deserialize` because its value may be written
/// two ways — `5min` or `300`, `512MiB` or `unlimited` — and each therefore
/// has to hand-write its schema too, since a derive can only reflect a derived
/// `Deserialize`.
///
/// Properties are deliberately absent, and that is what makes these *leaves*:
/// [`crate::schema`]'s walk descends `properties` and stops where there are
/// none, so `store.retain` is reported as one variable rather than as a
/// subtree. The `description` is the same sentence the visitor's `expecting()`
/// gives an operator who gets it wrong, so the documentation and the error
/// message are one string.
pub(crate) fn spellings(types: &[Type], description: &str) -> RefOr<Schema> {
    // Think: one helper for every multi-type setting, so the schema's `type` array and its
    // description are written once per type.
    ObjectBuilder::new()
        .schema_type(SchemaType::Array(types.to_vec()))
        .description(Some(description.to_owned()))
        .into()
}

impl<'de> Deserialize<'de> for RawDuration {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Think: `never` maps to `Duration::ZERO`, the sentinel `handle_cleanup` turns into `None`,
        // and an integer is read as seconds.
        struct DurationVisitor;

        impl de::Visitor<'_> for DurationVisitor {
            type Value = RawDuration;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a duration such as 5min, 1h 30min, a number of seconds, or 'never'")
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<RawDuration, E> {
                // Think: match `never` first, since `units::duration` rejects it.
                if text.trim().eq_ignore_ascii_case(NEVER) {
                    return Ok(RawDuration(Duration::ZERO));
                }
                units::duration(text).map(RawDuration).map_err(E::custom)
            }

            fn visit_u64<E: de::Error>(self, secs: u64) -> Result<RawDuration, E> {
                Ok(RawDuration(Duration::from_secs(secs)))
            }

            fn visit_i64<E: de::Error>(self, secs: i64) -> Result<RawDuration, E> {
                let secs = u64::try_from(secs)
                    .map_err(|_| E::custom(format!("a duration cannot be negative: {secs}")))?;
                self.visit_u64(secs)
            }
        }

        deserializer.deserialize_any(DurationVisitor)
    }
}

impl PartialSchema for RawDuration {
    fn schema() -> RefOr<Schema> {
        // Think: describe the two accepted input types with the same text `expecting` reports, so
        // the schema and the error message agree.
        spellings(
            &[Type::String, Type::Integer],
            "a duration such as 5min, 1h 30min, a number of seconds, or 'never'",
        )
    }
}

impl ToSchema for RawDuration {}

impl<'de> Deserialize<'de> for RawBytes {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Think: `unlimited` maps to `0`, the sentinel `handle_budget` turns into `None`, and an
        // integer is read as bytes.
        struct BytesVisitor;

        impl de::Visitor<'_> for BytesVisitor {
            type Value = RawBytes;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a size such as 512MiB, 2GB, a number of bytes, or 'unlimited'")
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<RawBytes, E> {
                // Think: match `unlimited` first, since `units::bytes` rejects it.
                if text.trim().eq_ignore_ascii_case(UNLIMITED) {
                    return Ok(RawBytes(0));
                }
                units::bytes(text).map(RawBytes).map_err(E::custom)
            }

            fn visit_u64<E: de::Error>(self, bytes: u64) -> Result<RawBytes, E> {
                Ok(RawBytes(bytes))
            }

            fn visit_i64<E: de::Error>(self, bytes: i64) -> Result<RawBytes, E> {
                let bytes = u64::try_from(bytes)
                    .map_err(|_| E::custom(format!("a size cannot be negative: {bytes}")))?;
                self.visit_u64(bytes)
            }
        }

        deserializer.deserialize_any(BytesVisitor)
    }
}

impl PartialSchema for RawBytes {
    fn schema() -> RefOr<Schema> {
        // Think: describe the two accepted input types with the same text `expecting` reports, so
        // the schema and the error message agree.
        spellings(
            &[Type::String, Type::Integer],
            "a size such as 512MiB, 2GB, a number of bytes, or 'unlimited'",
        )
    }
}

impl ToSchema for RawBytes {}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RawHttp {
    /// The address to bind. `127.0.0.1` by default, which is why a container
    /// image has to say `0.0.0.0` for the port to be reachable from outside
    /// the pod.
    pub host: Option<String>,
    /// The port to bind. `8080` by default.
    #[schema(maximum = 65535)]
    pub port: Option<u16>,
    /// A Unix socket to serve the API on as well, e.g.
    /// `/run/sismatic/sismatic.sock`. Unset by default.
    ///
    /// It adds a listener rather than replacing one: `host` and `port` are
    /// still bound, so a client on another machine reaches the server over TCP
    /// while one on this machine can use the socket. The file is created with
    /// mode `0660`, so access is granted by the socket's group, the way
    /// `docker.sock` grants it. A stale socket left by a process that died is
    /// removed at startup; a path that is not a socket, or one a running server
    /// still answers on, is refused.
    pub socket: Option<String>,
}

/// One entry of `sync.fields` as written. The two spellings — a bare name, and
/// a table that also pins an interval — parse into this one shape, so the
/// resolver has a single case to handle and a config may mix them freely.
///
/// `interval_secs` stays `Option<u64>` at this layer precisely because we must distinguish
/// "unset" from "given"  until [`resolve_config`]
/// collapses them. Also makes makes an explicit `interval_secs: 0`: means *never* rather than reading as
/// absent and inheriting the default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawField {
    pub name: String,
    pub interval_secs: Option<u64>,
}

impl RawField {
    /// A field that inherits whatever interval the layers below it resolve to.
    fn named(name: &str) -> Self {
        // Think: `interval_secs: None` means inherit, so a bare name takes the default interval.
        Self {
            name: name.to_owned(),
            interval_secs: None,
        }
    }

    /// Whether this entry is the `"*"` catch-all rather than one field's name.
    fn is_wildcard(&self) -> bool {
        self.name == ALL_FIELDS
    }
}

/// Provides parsing user feedback through `deny_unknown_fields`. Avoid accidental default value
/// from silently being used in due to a spelling mistake e.g. `intreval_secs`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFieldTable {
    name: String,
    interval_secs: Option<u64>,
}

/// Hand-written rather than `#[serde(untagged)]`: untagged reports every failure
/// as "data did not match any variant", which would throw away the precise
/// unknown-key error `RawFieldTable` produces. Dispatching on the input's own
/// shape keeps that error intact.
impl<'de> Deserialize<'de> for RawField {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        // Think: accept a bare string or a table, and parse the table through `RawFieldTable`, so
        // an unknown key in it is still refused by `deny_unknown_fields`.
        struct FieldVisitor;

        impl<'de> de::Visitor<'de> for FieldVisitor {
            type Value = RawField;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a field name, or a table with `name` and an optional `interval_secs`")
            }

            fn visit_str<E: de::Error>(self, name: &str) -> Result<RawField, E> {
                Ok(RawField::named(name))
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<RawField, A::Error> {
                // Think: hand the map to `RawFieldTable`, reusing serde's checks.
                let table = RawFieldTable::deserialize(MapAccessDeserializer::new(map))?;
                Ok(RawField {
                    name: table.name,
                    interval_secs: table.interval_secs,
                })
            }
        }

        deserializer.deserialize_any(FieldVisitor)
    }
}

impl PartialSchema for RawField {
    fn schema() -> RefOr<Schema> {
        // Think: the two spellings as two arms, the table one closed exactly as `RawFieldTable`
        // is, under the same text `expecting` reports, so the schema and the error message agree.
        // An array item, so `crate::schema`'s env walk never descends into it.
        let bare = ObjectBuilder::new().schema_type(SchemaType::Type(Type::String));
        let table = ObjectBuilder::new()
            .schema_type(SchemaType::Type(Type::Object))
            .property(
                "name",
                ObjectBuilder::new()
                    .schema_type(SchemaType::Type(Type::String))
                    .description(Some("A canonical field name, or `*` for every field.")),
            )
            .required("name")
            .property(
                "interval_secs",
                ObjectBuilder::new()
                    .schema_type(SchemaType::Type(Type::Integer))
                    .minimum(Some(0))
                    .description(Some(
                        "How often to poll this field, `0` being never. Absent means it \
                         inherits `sync.interval_secs`.",
                    )),
            )
            .additional_properties(Some(
                utoipa::openapi::schema::AdditionalProperties::FreeForm(false),
            ));
        utoipa::openapi::schema::OneOfBuilder::new()
            .item(bare)
            .item(table)
            .description(Some(
                "a field name, or a table with `name` and an optional `interval_secs`",
            ))
            .into()
    }
}

impl ToSchema for RawField {}

/// A fully-resolved server config: every field concrete, every path anchored.
/// Deliberately *not* `Deserialize` — the only way to obtain one is
/// [`resolve_config`], so no code path can skip it (folds in the default values).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    /// Where the fleet comes from, where runtime changes to it go, and — through
    /// those two — which of the pair a restart reads.
    pub inventory: InventoryConfig,
    pub intent_relay: IntentRelayConfig,
    pub sync: SyncConfig,
    pub store: StoreConfig,
    pub http: HttpConfig,
}

/// Represents command line input
///
/// Deliberately free of any `clap` types, so the command-line parser stays in
/// the composition root: `main` maps its own `Args` into this.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Overrides {
    pub inventory_config_path: Option<PathBuf>,
    pub host: Option<String>,
    pub port: Option<u16>,
    /// `--socket`. Relative to the working directory, like every flag path.
    pub socket: Option<PathBuf>,
}

impl ServerConfig {
    /// Fold the command line in above a config the file and the environment have
    /// already fully resolved — the whole of the top layer, in one place.
    ///
    /// `None` at a field means *the caller named nothing*, so the resolved value
    /// stands; [`Overrides::default`] is therefore the identity. That is what
    /// makes the composition root's flags `Option` with no clap-side defaults: a
    /// `default_value` would arrive here indistinguishable from a value the
    /// operator typed, and would silently outrank the config file every time.
    ///
    /// Note what does *not* happen to `inventory.config_path` here. It is not
    /// anchored to the config file's directory the way [`resolve_config`] anchors
    /// a path the file's `inventory.config_path` named, because a path typed at a shell prompt is
    /// relative to the process's working directory. Re-anchoring it would hand
    /// back the very file the flag set out to replace — see
    /// [the module docs](self#relative-paths).
    #[must_use]
    pub fn with_overrides(self, overrides: Overrides) -> Self {
        // Principle: command line over file (layered configuration): only the three flags in
        // `Overrides` replace values; every other section passes through unchanged.
        Self {
            inventory: InventoryConfig {
                config_path: overrides
                    .inventory_config_path
                    .unwrap_or(self.inventory.config_path),
                // No command-line flag reaches this one. It is a path resolved
                // against the config file's directory, so an override would have
                // to re-anchor it — the very ambiguity `config_path` above
                // documents, and one nobody has asked to take on for a file the
                // server writes rather than reads.
                runtime_config_path: self.inventory.runtime_config_path,
            },
            // No command-line flag reaches the relay, so it passes through
            // untouched — the same as `sync` and `store`.
            intent_relay: self.intent_relay,
            sync: self.sync,
            store: self.store,
            http: HttpConfig {
                host: overrides.host.unwrap_or(self.http.host),
                port: overrides.port.unwrap_or(self.http.port),
                socket: overrides.socket.or(self.http.socket),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncConfig {
    /// The interval a field inherits when it sets none explicitly, `None` means
    /// that inherited value is *never*.
    pub default_interval: Option<Duration>,
    /// Every field the config lists, each with its own resolved schedule —
    /// including the disabled ones, so a config's full intent stays legible.
    pub fields: Vec<FieldConfig>,
}

/// One field and its polling frequency
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldConfig {
    /// Canonical query name, e.g. `"RUNNING_STATE"`.
    pub name: String,
    /// How often to poll it, or `None` for never (`interval_secs: 0`).
    pub interval: Option<Duration>,
}

/// The store's resolved lifecycle: how far back it keeps, how often it prunes,
/// and how much it may hold.
///
/// Every `Option` here is a resolved *never*, not an unset value — the same
/// convention [`FieldConfig::interval`] uses. That is what makes the disabled
/// cases legible at the point they are read: `cleanup: None` is a deployment
/// that starts no sweeper, and `max_memory: None` is one with no cap, and
/// neither is a value someone forgot to fill in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreConfig {
    /// The oldest read to keep. See [`Retention`] for why the fixed-floor form
    /// needs `max_memory` under it.
    pub retain: Retention,
    /// How often to delete what `retain` has put out of scope, or `None` for
    /// never (`cleanup_interval: 0`).
    pub cleanup: Option<Duration>,
    /// The store's byte budget, or `None` for unbounded
    /// (`max_memory: unlimited`).
    pub max_memory: Option<u64>,
    /// Whether removing a device also drops the reads recorded for it.
    ///
    /// Off by default, and that is the safe direction: a device removed by
    /// mistake can be added back and its history is still there, where a purge
    /// cannot be undone. What it costs is orphaned series — which the retention
    /// window expires on its own schedule anyway, so nothing accumulates
    /// forever.
    ///
    /// It never touches the *write* log. A cancelled write stays readable at
    /// `GET /v1/writes/{id}` whatever this says, because a caller polling one
    /// has to be able to learn it was cancelled.
    pub cleanup_on_remove: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpConfig {
    pub host: String,
    pub port: u16,
    /// The Unix socket to serve on beside `host:port`, if any.
    pub socket: Option<PathBuf>,
}

// ---- the live surface ----------------------------------------------------
//
// Everything above resolves a config *once*, from a document. What follows is
// the same question asked again while the process runs: what is it running
// under, and what would it be running under if this patch were applied. Both
// are pure functions of their arguments, as `resolve_config` is — the channels
// and the store handles that make an answer take effect live in `dynamic`, and
// nothing here can perform anything.
//
// They live in this module rather than beside those channels because of what
// they have to reuse. A patched schedule is folded by `resolve_fields`, the very
// function the file goes through, so `'*'` expands the same way and a per-field
// override beats an inherited interval the same way. A patched duration is read
// by the same `Deserialize` impls, so `retain: "30d"` over HTTP is the text
// `retain: 30d` in the file, error messages included. The alternative is a
// second resolver that agrees with this one by inspection.

/// Where the running config came from, so it can be read again.
///
/// The composition root holds one of these for the life of the process, and
/// `POST /v1/config/reload` is [`load`](Self::load) called a second time. That
/// is the whole of the reload story, and the reason it is a *type* rather than a
/// path passed around: a reload that read the file but forgot the environment,
/// or the flags, would resolve to something the process never started with and
/// would look for all the world like a working reload.
#[derive(Debug, Clone)]
pub struct ConfigSource {
    /// The document to read, as the three-layer fallback in `main` settled it.
    pub path: PathBuf,
    /// The layer neither the file nor the environment can express: what the
    /// operator typed. Kept because a reload has to fold it in again — a
    /// deployment started with `--port 9999` would otherwise see the file's port
    /// as a change on every reload, and be refused forever.
    pub overrides: Overrides,
}

impl ConfigSource {
    /// Read the file, merge the environment over it, and fold the flags in
    /// above both.
    ///
    /// # Errors
    ///
    /// [`LoadError::Version`] for a document at another `schema_version`, and
    /// otherwise whatever the `config` crate makes of a missing or malformed
    /// one, including the unknown-key errors `deny_unknown_fields` produces.
    pub fn load(&self) -> Result<ServerConfig, LoadError> {
        self.load_with_env(env_source())
    }

    /// [`load`](Self::load) against an explicit environment, for the reason
    /// [`get_configuration_with_env`] exists: `std::env::set_var` is `unsafe`
    /// and shared by every test on the process.
    ///
    /// # Errors
    ///
    /// As [`load`](Self::load).
    pub fn load_with_env(&self, env: EnvSource) -> Result<ServerConfig, LoadError> {
        Ok(get_configuration_with_env(&self.path, env)?.with_overrides(self.overrides.clone()))
    }

    /// Which layer named each inventory path — the startup log's answer to
    /// "why is it reading *that* file?".
    ///
    /// # Errors
    ///
    /// Whatever the `config` crate makes of an unreadable file or environment;
    /// in practice [`load`](Self::load) has already succeeded on the same inputs.
    pub fn inventory_origins(&self) -> Result<InventoryOrigins, LoadError> {
        self.inventory_origins_with_env(&env_source())
    }

    /// [`inventory_origins`](Self::inventory_origins) against an explicit
    /// environment, for the reason [`get_configuration_with_env`] exists.
    ///
    /// # Errors
    ///
    /// As [`inventory_origins`](Self::inventory_origins).
    pub fn inventory_origins_with_env(
        &self,
        env: &EnvSource,
    ) -> Result<InventoryOrigins, LoadError> {
        inventory_origins(
            config::File::from(self.path.as_path()),
            env,
            &self.overrides,
        )
    }
}

/// The config key `inventory.config_path`, as the file and the environment spell it.
pub const INVENTORY_CONFIG_PATH_KEY: &str = "inventory.config_path";
/// The config key `inventory.runtime_config_path`.
pub const INVENTORY_RUNTIME_CONFIG_PATH_KEY: &str = "inventory.runtime_config_path";

/// The environment variable that reaches config key `key` (dotted path), by
/// the one naming rule [`env_source`] reads: prefix, then the path upper-cased
/// with `.` replaced by the separator.
#[must_use]
pub fn env_var(key: &str) -> String {
    format!(
        "{ENV_PREFIX}{ENV_SEPARATOR}{}",
        key.to_uppercase().replace('.', ENV_SEPARATOR)
    )
}

/// The layer that settled one setting, most specific first — the same order
/// the layers win in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Typed on the command line.
    Flag,
    /// A `SISMATIC_SERVER__…` environment variable.
    Environment,
    /// Written in the server config file.
    File,
    /// Nothing named it; the built-in default (or, for an optional setting, unset).
    Default,
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Origin::Flag => "flag",
            Origin::Environment => "environment",
            Origin::File => "file",
            Origin::Default => "default",
        })
    }
}

/// Where each inventory path came from. See [`ConfigSource::inventory_origins`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InventoryOrigins {
    pub config_path: Origin,
    pub runtime_config_path: Origin,
}

/// Ask each layer, in precedence order, whether it names the key.
///
/// Reads the very sources [`raw_config`] merges — the same [`EnvSource`], so
/// `ignore_empty` and the prefix rule cannot be re-spelled differently here —
/// but one at a time rather than merged, since merging is what erases the
/// answer. Generic over the file source so tests can feed text.
fn inventory_origins(
    file: impl config::Source + Send + Sync + 'static,
    env: &EnvSource,
    overrides: &Overrides,
) -> Result<InventoryOrigins, LoadError> {
    let file = config::Config::builder().add_source(file).build()?;
    let env = config::Source::collect(env)?;
    let layer = |key: &str| {
        if env.contains_key(key) {
            Origin::Environment
        } else if file.get::<config::Value>(key).is_ok() {
            Origin::File
        } else {
            Origin::Default
        }
    };
    Ok(InventoryOrigins {
        config_path: if overrides.inventory_config_path.is_some() {
            Origin::Flag
        } else {
            layer(INVENTORY_CONFIG_PATH_KEY)
        },
        // No flag reaches it; see `with_overrides`.
        runtime_config_path: layer(INVENTORY_RUNTIME_CONFIG_PATH_KEY),
    })
}

/// Why a patch was not applied.
///
/// Two cases, and they are two different people's problems — which is why the
/// caller gets a status apiece rather than one string. See
/// [`sismatic_http_api::ConfigRefusal`], the port's spelling of the same
/// distinction, plus the third case only a reload can produce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchError {
    /// A value that could not be read, named with the key it was written under.
    Malformed(String),
    /// A setting that cannot change while the process runs.
    Fixed(String),
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatchError::Malformed(msg) | PatchError::Fixed(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for PatchError {}

/// A resolved config as the API serves it.
///
/// Every value rendered in the vocabulary the config file uses, which is what
/// makes the result a valid patch: `retain` comes back as `30days` and goes back
/// in as `30days`, and [`patched`] reads it with the same `Deserialize` impl the
/// file goes through. `settings_round_trip` pins that.
#[must_use]
pub fn document(cfg: &ServerConfig) -> ConfigDocument {
    // Principle: round trip (`patched(cfg, document(cfg))` is a no-op): every interval is written
    // out, never omitted, because an omitted one would mean "inherit" on the way back.
    ConfigDocument {
        sync: SyncSettings {
            interval_secs: secs(cfg.sync.default_interval),
            fields: cfg
                .sync
                .fields
                .iter()
                .map(|field| FieldSettings {
                    name: field.name.clone(),
                    // Always `Some` in a document: an absent interval means
                    // *inherit* on the way back in, and a document that left it
                    // out would re-inherit rather than restate. Never is `0`.
                    interval_secs: Some(secs(field.interval)),
                })
                .collect(),
        },
        store: StoreSettings {
            retain: render_retention(&cfg.store.retain),
            cleanup_interval: cfg.store.cleanup.map_or_else(
                || NEVER.to_owned(),
                |every| humantime::format_duration(every).to_string(),
            ),
            max_memory: cfg
                .store
                .max_memory
                .map_or_else(|| UNLIMITED.to_owned(), units::format_bytes),
        },
        intent_relay: RelaySettings {
            // Saturating rather than wrapping, and unreachable either way: a
            // poll delay is a `u64` of milliseconds on the way in, so the only
            // way past `u64::MAX` here is a value that could not have been
            // configured.
            poll_ms: u64::try_from(cfg.intent_relay.poll.as_millis()).unwrap_or(u64::MAX),
            max_attempts: cfg.intent_relay.max_attempts,
        },
        http: HttpSettings {
            host: cfg.http.host.clone(),
            port: cfg.http.port,
            socket: cfg
                .http
                .socket
                .as_ref()
                .map(|path| path.display().to_string()),
        },
        inventory: sismatic_api_types::InventorySettings {
            config_path: cfg.inventory.config_path.display().to_string(),
            runtime_config_path: cfg
                .inventory
                .runtime_config_path
                .as_ref()
                .map(|path| path.display().to_string()),
        },
    }
}

/// The whole of the document's "off" convention in one function: `0` seconds is
/// *never*, and never is `0` seconds.
fn secs(interval: Option<Duration>) -> u64 {
    interval.map_or(0, |every| every.as_secs())
}

/// Render a retention as text that reads back as itself.
///
/// Deliberately not [`Retention`]'s [`Display`](fmt::Display), which writes a
/// fixed floor as `since 2026-01-01T00:00:00.000Z` — prose for a startup log,
/// and not something the parser accepts. This is the wire, where the only
/// property that matters is that what comes out goes back in.
fn render_retention(retain: &Retention) -> String {
    // Think: render each `Retention` case in a spelling its `Deserialize` accepts, so the
    // document parses back to the same value.
    match retain {
        Retention::Forever => FOREVER.to_owned(),
        Retention::Age(age) => humantime::format_duration(*age).to_string(),
        Retention::Since(floor) => floor.0.clone(),
    }
}

/// Fold `patch` onto `current` and return what the settings would become.
///
/// Pure and total: it reads no file, touches no channel and starts nothing. That
/// is what makes the request atomic — [`dynamic`](crate::dynamic) calls this
/// first and publishes only if it returns `Ok`, so a patch with one bad duration
/// among five good ones changes none of the five.
///
/// # Errors
///
/// [`PatchError::Malformed`] for a value that cannot be read, naming the key and
/// the spellings that would have worked; [`PatchError::Fixed`] for a setting
/// that cannot change while the process runs, named with what it is and what was
/// asked for.
pub fn patched(current: &ServerConfig, patch: &ConfigPatch) -> Result<ServerConfig, PatchError> {
    // Principle: validate before change: a patch that moves a fixed setting is refused before
    // any other section is read, so a refused patch changes nothing.
    // The fixed settings first, so a patch that names one is refused before
    // anything else in it is read. Naming one at the value it already has is not
    // a change — which is what lets a whole document be sent back unaltered, and
    // what lets a reloaded file that only moved a poll interval through.
    if let Some(http) = &patch.http
        && (http.host != current.http.host || http.port != current.http.port)
    {
        return Err(PatchError::Fixed(format!(
            "http is fixed until this process restarts: it is bound to {}:{} and \
             cannot be moved to {}:{} without rebinding the listener, which would \
             drop every connection in flight",
            current.http.host, current.http.port, http.host, http.port
        )));
    }
    // The socket for the same reason as the address, compared as the document
    // spells it so a `GET /v1/config` sent back unaltered is no change.
    if let Some(http) = &patch.http {
        let bound = current
            .http
            .socket
            .as_ref()
            .map(|path| path.display().to_string());
        if http.socket != bound {
            return Err(PatchError::Fixed(format!(
                "http.socket is fixed until this process restarts: it is {} and \
                 cannot become {} without rebinding the listener",
                bound.as_deref().unwrap_or("unset"),
                http.socket.as_deref().unwrap_or("unset"),
            )));
        }
    }

    // Both inventory paths, refused by name. They are fixed for related but
    // distinct reasons: the first named the document the registry — and its open
    // SSH sessions — was built from, and the second names a file this process may
    // already have written, so moving it mid-run would leave two of them each
    // describing a fleet nobody is running.
    if let Some(inventory) = &patch.inventory {
        let config_path = current.inventory.config_path.display().to_string();
        if let Some(named) = &inventory.config_path
            && *named != config_path
        {
            return Err(PatchError::Fixed(format!(
                "inventory.config_path is fixed until this process restarts: the device \
                 registry — and its open SSH sessions — was built from \
                 '{config_path}', and pointing it at '{named}' means building another one"
            )));
        }

        let runtime = current
            .inventory
            .runtime_config_path
            .as_ref()
            .map(|path| path.display().to_string());
        if inventory.runtime_config_path.is_some() && inventory.runtime_config_path != runtime {
            return Err(PatchError::Fixed(format!(
                "inventory.runtime_config_path is fixed until this process restarts: this \
                 server persists the fleet to {}, and moving that mid-run would leave two \
                 files each describing a fleet nobody is running",
                runtime.as_deref().unwrap_or("nowhere")
            )));
        }
    }

    Ok(ServerConfig {
        // Both fixed, and checked above — carried forward rather than taken from
        // the patch, so a patch that names them at their current values is the
        // no-op the round trip promises.
        inventory: current.inventory.clone(),
        intent_relay: patched_relay(&current.intent_relay, patch.intent_relay.as_ref()),
        sync: patched_sync(&current.sync, patch.sync.as_ref())?,
        store: patched_store(&current.store, patch.store.as_ref())?,
        http: current.http.clone(),
    })
}

/// The relay half of [`patched`]. Infallible — both keys are already numbers by
/// the time serde has parsed the body, so there is nothing here to read wrong.
fn patched_relay(current: &IntentRelayConfig, patch: Option<&RelayPatch>) -> IntentRelayConfig {
    // Think: an absent section keeps the current relay config, and each present key goes
    // through the same clamp as the file (`handle_poll`, `effective_attempts`).
    let Some(patch) = patch else {
        return current.clone();
    };
    IntentRelayConfig {
        poll: patch.poll_ms.map_or(current.poll, handle_poll),
        max_attempts: patch
            .max_attempts
            .map_or(current.max_attempts, effective_attempts),
    }
}

/// The sync half of [`patched`]: the three ways a schedule patch composes.
///
/// See [`SyncPatch`] for the rules and why the middle one is worth having. What
/// is worth noting *here* is that all three end at [`resolve_fields`], so a
/// patched schedule and a parsed one are folded by one function — wildcard,
/// duplicate handling, inheritance and all.
fn patched_sync(current: &SyncConfig, patch: Option<&SyncPatch>) -> Result<SyncConfig, PatchError> {
    // Principle: one resolution path: a patched schedule goes through `resolve_fields`, the
    // same function the file uses, so the two cannot disagree on a field.
    // A section naming neither key is a section that says nothing, and it is
    // what `{"sync":{}}` is. Kept distinct from an absent section only so the
    // clone below is the one obvious answer to both.
    let Some(patch) = patch.filter(|p| p.interval_secs.is_some() || p.fields.is_some()) else {
        return Ok(current.clone());
    };

    let default_interval = patch
        .interval_secs
        .map_or(current.default_interval, handle_interval);

    let raw = match &patch.fields {
        // The schedule as stated. An entry naming no interval inherits, exactly
        // as in the file.
        Some(fields) => fields
            .iter()
            .map(|field| {
                known(&field.name)?;
                Ok(RawField {
                    name: field.name.clone(),
                    interval_secs: field.interval_secs,
                })
            })
            .collect::<Result<Vec<_>, PatchError>>()?,
        // `interval_secs` alone: every field currently scheduled, re-timed to it.
        // `RawField::named` is the inheriting spelling, so the new default
        // reaches all of them.
        None => current
            .fields
            .iter()
            .map(|field| RawField::named(&field.name))
            .collect(),
    };

    Ok(SyncConfig {
        default_interval,
        fields: resolve_fields(raw, default_interval),
    })
}

/// Refuse a field name that is not one core can query.
///
/// The one validation the file does not do, and the asymmetry is deliberate: a
/// misspelled field in a config file is caught at the next startup by a poll
/// loop that logs "unknown query field" and does not start, which is a line in a
/// log nobody is reading — but it is also the only answer available, since
/// [`resolve_config`] is infallible and a server that refused to start over one
/// typo would be worse. A misspelled field in a *request* has someone waiting
/// for the answer, so the answer is a refusal rather than a `200` and a schedule
/// with a hole in it.
///
/// The name itself is not rewritten here. [`resolve_fields`] canonicalizes every
/// spelling on both paths, so an accepted synonym comes back as the name
/// `GET /v1/reads` publishes without this function having a second opinion.
fn known(name: &str) -> Result<(), PatchError> {
    // Think: accept `*` or any name `Query` parses, and name `GET /v1/reads` in the refusal so
    // the caller can find the valid names.
    if name == ALL_FIELDS || Query::from_str(name).is_ok() {
        return Ok(());
    }
    Err(PatchError::Malformed(format!(
        "sync.fields: '{name}' is not a field this server can query; \
         GET /v1/reads lists every name that is, and '*' stands for all of them"
    )))
}

/// The store half of [`patched`]. Every value goes through the very
/// `Deserialize` impl the config file goes through — see [`setting`].
fn patched_store(
    current: &StoreConfig,
    patch: Option<&StorePatch>,
) -> Result<StoreConfig, PatchError> {
    // Think: each present key is parsed by the type the file uses for it (`Retention`,
    // `RawDuration`, `RawBytes`), so a patch accepts the same spellings as the file.
    let Some(patch) = patch else {
        return Ok(current.clone());
    };

    Ok(StoreConfig {
        retain: match &patch.retain {
            Some(text) => setting::<Retention>(text, "store.retain")?,
            None => current.retain.clone(),
        },
        cleanup: match &patch.cleanup_interval {
            Some(text) => handle_cleanup(setting::<RawDuration>(text, "store.cleanup_interval")?.0),
            None => current.cleanup,
        },
        max_memory: match &patch.max_memory {
            Some(text) => handle_budget(setting::<RawBytes>(text, "store.max_memory")?.0),
            None => current.max_memory,
        },
        // Not patchable: it is a policy about *removal*, and the removal
        // routes are not the config scope's. Carried forward so a `PATCH` that
        // names the other three store settings leaves it where it was.
        cleanup_on_remove: current.cleanup_on_remove,
    })
}

/// Read one setting out of the text a request wrote it as, using the type's own
/// `Deserialize`.
///
/// The seam that keeps the two ways into this server saying the same thing.
/// `retain: 30d` in a file and `"retain": "30d"` in a `PATCH` body are the same
/// characters reaching the same visitor, so a spelling accepted in one is
/// accepted in the other, `forever` and `never` and `unlimited` included — and
/// the message a bad one produces is the message the config file would have
/// produced, which is the one already written to be read by an operator.
///
/// A `StrDeserializer` rather than a `serde_json::Value`: the visitors dispatch
/// on the input's shape, and everything here arrives as a string. The numeric
/// arms they carry for the environment's sake are unreachable from this path and
/// unnecessary — `"3600"` is a string that `units::duration` parses as seconds.
fn setting<T: serde::de::DeserializeOwned>(text: &str, key: &str) -> Result<T, PatchError> {
    let deserializer = de::value::StrDeserializer::<de::value::Error>::new(text);
    T::deserialize(deserializer).map_err(|err| PatchError::Malformed(format!("{key}: {err}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    use sismatic_api_types::Timestamp;

    /// Parse config *text* with a stated environment rather than a file: these
    /// tests exercise the same merge and the same serde surface the real loader
    /// uses, with no filesystem and no process environment involved.
    ///
    /// `vars` is spelled the way an operator would spell it, `SISMATIC_SERVER__` and
    /// all, because [`env_source`] filters an injected map by prefix exactly as
    /// it filters the real environment — so a test that gets the prefix wrong
    /// fails the same way a deployment would.
    ///
    /// The text is read as a document at [`SCHEMA_VERSION`] without having to
    /// say so: the version is layered *under* it, so a test states only the
    /// keys it is about, and one that writes its own `schema_version` still
    /// decides it. [`try_unversioned`] is the same load without that layer.
    fn try_raw(text: &str, vars: &[(&str, &str)]) -> Result<RawServerConfig, LoadError> {
        let versioned = config::Config::builder()
            .set_default(SCHEMA_VERSION_KEY, SCHEMA_VERSION)
            .expect("a default")
            .add_source(config::File::from_str(text, config::FileFormat::Yaml))
            .build()
            .map_err(LoadError::Config)?;
        raw_config(versioned, env(vars))
    }

    /// [`try_raw`] without the version layered under the text, for the tests
    /// about the version itself.
    fn try_unversioned(text: &str, vars: &[(&str, &str)]) -> Result<RawServerConfig, LoadError> {
        raw_config(
            config::File::from_str(text, config::FileFormat::Yaml),
            env(vars),
        )
    }

    /// An environment of exactly `vars`.
    fn env(vars: &[(&str, &str)]) -> EnvSource {
        let vars = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        env_source().source(Some(vars))
    }

    fn raw(text: &str) -> RawServerConfig {
        try_raw(text, &[]).expect("building config")
    }

    fn resolve(base: &str, text: &str) -> ServerConfig {
        resolve_config(Path::new(base), raw(text))
    }

    /// [`resolve`] with an environment layered over the text.
    fn resolve_env(base: &str, text: &str, vars: &[(&str, &str)]) -> ServerConfig {
        resolve_config(
            Path::new(base),
            try_raw(text, vars).expect("building config"),
        )
    }

    /// The field list a config that names none should resolve to: `DEFAULT_FIELDS`
    /// is the wildcard, so that is core's whole catalog at one interval, in
    /// catalog order.
    ///
    /// Spelled from [`Query::ALL`] rather than enumerated, so a query added to
    /// core is not a test edit here — the catalog has one source of truth and the
    /// tests read it. It is deliberately *not* run through [`resolve_fields`]:
    /// that is the code under test, and a test that calls it would agree with it
    /// however wrong it got. What is restated here is only the claim "everything,
    /// at one interval", which changing `DEFAULT_FIELDS` should cost a line to
    /// update. How the wildcard expands, orders, and yields to overrides is the
    /// subject of the wildcard tests below, not of this helper.
    fn built_in_fields(interval: Option<Duration>) -> Vec<FieldConfig> {
        Query::ALL
            .iter()
            .map(|q| FieldConfig {
                name: q.name().to_owned(),
                interval,
            })
            .collect()
    }

    /// `(name, secs)` pairs — `None` being *never* — the shape assertions about
    /// a schedule read best in.
    fn schedule(cfg: &ServerConfig) -> Vec<(&str, Option<u64>)> {
        cfg.sync
            .fields
            .iter()
            .map(|f| (f.name.as_str(), f.interval.map(|i| i.as_secs())))
            .collect()
    }

    #[test]
    fn devices_path_falls_back_to_the_built_in_default() {
        let cfg = resolve("", "{}");
        assert_eq!(cfg.inventory.config_path, PathBuf::from("inventory.toml"));
    }

    /// The key moved under `inventory`, and both old spellings — the second one
    /// inside the `defaults` table version 2 no longer has — are refused rather
    /// than ignored.
    ///
    /// `deny_unknown_fields` is what does it, which is the good kind of
    /// breaking: a config written against the old layout fails to start, naming
    /// the key, instead of silently reading its devices from somewhere else.
    #[test]
    fn the_old_devices_config_path_spellings_are_refused() {
        for text in [
            "devices_config_path: pool.toml\n",
            "defaults:\n  devices_config_path: pool.toml\n",
        ] {
            assert!(
                try_raw(text, &[]).is_err(),
                "`{text}` should no longer load; the key is `inventory.config_path`"
            );
        }
    }

    #[test]
    fn relative_devices_path_is_anchored_to_the_config_file_directory() {
        let cfg = resolve(
            "/etc/sismatic",
            "inventory:\n  config_path: inventory.toml\n",
        );
        assert_eq!(
            cfg.inventory.config_path,
            PathBuf::from("/etc/sismatic/inventory.toml")
        );
    }

    #[test]
    fn absolute_devices_path_ignores_the_config_file_directory() {
        let cfg = resolve(
            "/etc/sismatic",
            "inventory:\n  config_path: /srv/inventory.toml\n",
        );
        assert_eq!(
            cfg.inventory.config_path,
            PathBuf::from("/srv/inventory.toml")
        );
    }

    /// The second path in the section is anchored the same way, so the two keys
    /// behave alike — which is half the reason they now sit together.
    #[test]
    fn the_runtime_config_path_is_anchored_the_same_way() {
        let cfg = resolve(
            "/etc/sismatic",
            "inventory:\n  runtime_config_path: inventory.state.toml\n",
        );
        assert_eq!(
            cfg.inventory.runtime_config_path,
            Some(PathBuf::from("/etc/sismatic/inventory.state.toml"))
        );
    }

    #[test]
    fn base_dir_of_a_bare_filename_is_the_working_directory() {
        assert_eq!(base_dir(Path::new("configuration.yaml")), Path::new(""));
        assert_eq!(
            base_dir(Path::new("/etc/sismatic/configuration.yaml")),
            Path::new("/etc/sismatic")
        );
    }

    #[test]
    fn each_key_reads_its_own_section_and_then_the_built_in() {
        let cfg = resolve("", "sync:\n  fields: [FIRMWARE]\nhttp:\n  host: 0.0.0.0\n");
        // key set -> the section's value
        assert_eq!(cfg.http.host, "0.0.0.0");
        // key unset -> the built-in, with nothing in between
        assert_eq!(cfg.http.port, DEFAULT_PORT);
        assert_eq!(
            cfg.sync.default_interval,
            Some(Duration::from_secs(DEFAULT_INTERVAL_SECS))
        );
        assert_eq!(schedule(&cfg), [("FIRMWARE", Some(DEFAULT_INTERVAL_SECS))]);
    }

    /// Version 2 removed the `defaults` table, and a document that still has
    /// one is refused by name rather than having its fallbacks ignored.
    #[test]
    fn the_defaults_table_is_refused() {
        let err = try_raw("defaults:\n  interval_secs: 7\n", &[]).unwrap_err();
        assert!(matches!(err, LoadError::Config(_)), "{err}");
        assert!(err.to_string().contains("defaults"), "{err}");
    }

    /// The migration the refusal above asks for changes nothing: a version-1
    /// document that leaned on `defaults` and its version-2 rewrite, with each
    /// key moved into its own section, resolve to the same config — and so
    /// `GET /v1/config` serves the same document before and after.
    #[test]
    fn a_migrated_document_resolves_as_its_original_did() {
        let migrated = resolve(
            "",
            "sync:\n  interval_secs: 7\n  fields:\n    - RUNNING_STATE\n    - name: FIRMWARE\n      interval_secs: 3600\nhttp:\n  host: 0.0.0.0\n  port: 9999\n",
        );
        // What the version-1 resolver made of
        //   defaults: { interval_secs: 7, port: 9999, fields: [RUNNING_STATE, {FIRMWARE, 3600}] }
        //   http: { host: 0.0.0.0 }
        // stated as its result, since that resolver no longer exists to ask.
        assert_eq!(migrated.sync.default_interval, Some(Duration::from_secs(7)));
        assert_eq!(
            schedule(&migrated),
            [("RUNNING_STATE", Some(7)), ("FIRMWARE", Some(3600))]
        );
        assert_eq!(
            (migrated.http.host.as_str(), migrated.http.port),
            ("0.0.0.0", 9999)
        );
    }

    #[test]
    fn a_document_without_a_version_is_refused_with_directions() {
        let err = try_unversioned("http:\n  port: 9000\n", &[]).unwrap_err();
        assert!(matches!(err, LoadError::Version { found: None }), "{err}");
        let message = err.to_string();
        assert!(message.contains("schema_version: 2"), "{message}");
        assert!(message.contains("defaults"), "{message}");
    }

    #[test]
    fn only_schema_version_2_is_read() {
        for (text, found) in [
            ("schema_version: 1\n", "1"),
            ("schema_version: 99\n", "99"),
            ("schema_version: two\n", "two"),
        ] {
            let err = try_unversioned(text, &[]).unwrap_err();
            match &err {
                LoadError::Version {
                    found: Some(written),
                } => assert_eq!(written, found),
                other => panic!("{text:?} should be a version refusal, got {other}"),
            }
            assert!(err.to_string().contains("schema_version: 2"), "{err}");
        }
        try_unversioned("schema_version: 2\n", &[]).expect("the current version loads");
    }

    /// The version is checked before the keys it governs, wherever it is
    /// written: a newer file is told it is newer, not that its first
    /// unfamiliar key is unknown.
    #[test]
    fn the_version_is_read_before_the_keys_it_governs() {
        let err = try_unversioned("defaults:\n  port: 1\nschema_version: 3\n", &[]).unwrap_err();
        assert!(matches!(err, LoadError::Version { .. }), "{err}");
    }

    /// The version belongs to the file, so the environment cannot supply it —
    /// and cannot overrule it either.
    #[test]
    fn the_environment_cannot_state_the_version() {
        let err = try_unversioned("{}", &[("SISMATIC_SERVER__SCHEMA_VERSION", "2")]).unwrap_err();
        assert!(matches!(err, LoadError::Version { found: None }), "{err}");
        try_unversioned(
            "schema_version: 2\n",
            &[("SISMATIC_SERVER__SCHEMA_VERSION", "3")],
        )
        .expect("the file's version stands");
    }

    #[test]
    fn a_bare_field_name_inherits_the_sync_interval() {
        let cfg = resolve(
            "",
            "sync:\n  interval_secs: 5\n  fields: [RUNNING_STATE, FIRMWARE]\n",
        );
        assert_eq!(
            schedule(&cfg),
            [("RUNNING_STATE", Some(5)), ("FIRMWARE", Some(5))]
        );
    }

    #[test]
    fn a_field_may_pin_its_own_interval_above_the_sync_default() {
        let cfg = resolve(
            "",
            "sync:\n  interval_secs: 5\n  fields:\n    - RUNNING_STATE\n    - name: FIRMWARE\n      interval_secs: 3600\n",
        );
        assert_eq!(
            schedule(&cfg),
            [("RUNNING_STATE", Some(5)), ("FIRMWARE", Some(3600))]
        );
    }

    #[test]
    fn a_field_table_without_an_interval_still_inherits() {
        // The table spelling is about *being able* to override, not about
        // having to: naming a field as a table must not change its schedule.
        let cfg = resolve(
            "",
            "sync:\n  interval_secs: 5\n  fields:\n    - name: RUNNING_STATE\n",
        );
        assert_eq!(schedule(&cfg), [("RUNNING_STATE", Some(5))]);
    }

    #[test]
    fn a_field_override_survives_every_layer_below_it() {
        // built-in -> sync -> field, each beating the one before.
        let cfg = resolve(
            "",
            "sync:\n  interval_secs: 5\n  fields:\n    - RUNNING_STATE\n    - name: FIRMWARE\n      interval_secs: 3600\n",
        );
        assert_eq!(cfg.sync.default_interval, Some(Duration::from_secs(5)));
        assert_eq!(
            schedule(&cfg),
            [("RUNNING_STATE", Some(5)), ("FIRMWARE", Some(3600))]
        );
    }

    #[test]
    fn the_built_in_interval_reaches_fields_that_override_nothing() {
        let cfg = resolve("", "sync:\n  fields: [RUNNING_STATE]\n");
        assert_eq!(
            schedule(&cfg),
            [("RUNNING_STATE", Some(DEFAULT_INTERVAL_SECS))]
        );
    }

    /// What a field resolved to, by name — the shape wildcard assertions read
    /// best in, since the expansion is far too long to write out.
    fn interval_of(cfg: &ServerConfig, name: &str) -> Option<Option<u64>> {
        cfg.sync
            .fields
            .iter()
            .find(|f| f.name == name)
            .map(|f| f.interval.map(|i| i.as_secs()))
    }

    #[test]
    fn the_wildcard_expands_to_exactly_the_fields_core_can_query() {
        // The property that makes the wildcard worth having: this is core's
        // catalog, so a query added there is polled with no config edit. If this
        // ever needs updating because core grew a field, the wildcard is broken.
        let cfg = resolve("", "sync:\n  fields: ['*']\n");

        let expanded: Vec<&str> = cfg.sync.fields.iter().map(|f| f.name.as_str()).collect();
        let catalog: Vec<&str> = Query::ALL.iter().map(|q| q.name()).collect();
        assert_eq!(expanded, catalog);
    }

    #[test]
    fn the_wildcard_fills_with_the_inherited_interval() {
        let cfg = resolve("", "sync:\n  interval_secs: 300\n  fields: ['*']\n");
        assert_eq!(interval_of(&cfg, "RUNNING_STATE"), Some(Some(300)));
        assert_eq!(interval_of(&cfg, "MAC_ADDRESS"), Some(Some(300)));
    }

    #[test]
    fn an_override_beats_the_wildcard_and_leaves_the_rest_alone() {
        let cfg = resolve(
            "",
            "sync:\n  interval_secs: 300\n  fields:\n    - '*'\n    - name: RUNNING_STATE\n      interval_secs: 5\n    - name: MAC_ADDRESS\n      interval_secs: 0\n",
        );
        assert_eq!(interval_of(&cfg, "RUNNING_STATE"), Some(Some(5)));
        assert_eq!(interval_of(&cfg, "MAC_ADDRESS"), Some(None));
        // ...and every other field still came along at the inherited interval.
        assert_eq!(interval_of(&cfg, "FIRMWARE"), Some(Some(300)));
        assert_eq!(cfg.sync.fields.len(), Query::ALL.len());
    }

    #[test]
    fn an_override_above_the_wildcard_works_the_same_as_one_below_it() {
        // The wildcard fills rather than asserts, so neither ordering can
        // silently lose the override.
        let above = resolve(
            "",
            "sync:\n  interval_secs: 300\n  fields:\n    - name: RUNNING_STATE\n      interval_secs: 5\n    - '*'\n",
        );
        let below = resolve(
            "",
            "sync:\n  interval_secs: 300\n  fields:\n    - '*'\n    - name: RUNNING_STATE\n      interval_secs: 5\n",
        );
        assert_eq!(interval_of(&above, "RUNNING_STATE"), Some(Some(5)));
        assert_eq!(interval_of(&below, "RUNNING_STATE"), Some(Some(5)));
        assert_eq!(above.sync.fields.len(), below.sync.fields.len());
    }

    #[test]
    fn the_wildcard_may_pin_the_interval_it_fills_with() {
        let cfg = resolve(
            "",
            "sync:\n  interval_secs: 30\n  fields:\n    - name: '*'\n      interval_secs: 600\n",
        );
        assert_eq!(interval_of(&cfg, "FIRMWARE"), Some(Some(600)));
        assert_eq!(interval_of(&cfg, "RUNNING_STATE"), Some(Some(600)));
    }

    #[test]
    fn a_disabled_wildcard_lists_the_catalog_switched_off() {
        // The opt-in shape: enumerate everything as *never*, then name the few
        // fields worth polling.
        let cfg = resolve(
            "",
            "sync:\n  fields:\n    - name: '*'\n      interval_secs: 0\n    - name: RUNNING_STATE\n      interval_secs: 5\n",
        );
        assert_eq!(interval_of(&cfg, "RUNNING_STATE"), Some(Some(5)));
        assert_eq!(interval_of(&cfg, "FIRMWARE"), Some(None));
        assert_eq!(cfg.sync.fields.len(), Query::ALL.len());
    }

    #[test]
    fn a_field_is_emitted_once_however_often_it_is_mentioned() {
        let cfg = resolve(
            "",
            "sync:\n  interval_secs: 30\n  fields:\n    - '*'\n    - '*'\n    - RUNNING_STATE\n    - name: RUNNING_STATE\n      interval_secs: 5\n",
        );
        assert_eq!(cfg.sync.fields.len(), Query::ALL.len());
        // ...and among explicit mentions the last one decides.
        assert_eq!(interval_of(&cfg, "RUNNING_STATE"), Some(Some(5)));
    }

    #[test]
    fn the_wildcard_takes_the_sync_interval() {
        let cfg = resolve("", "sync:\n  interval_secs: 300\n  fields: ['*']\n");
        assert_eq!(cfg.sync.fields.len(), Query::ALL.len());
        assert_eq!(interval_of(&cfg, "FIRMWARE"), Some(Some(300)));
    }

    #[test]
    fn without_a_wildcard_only_the_named_fields_are_polled() {
        // The wildcard is opt-in: naming fields explicitly must not drag the
        // rest of the catalog in behind them.
        let cfg = resolve("", "sync:\n  fields: [RUNNING_STATE]\n");
        assert_eq!(cfg.sync.fields.len(), 1);
        assert_eq!(interval_of(&cfg, "FIRMWARE"), None);
    }

    #[test]
    fn a_zero_interval_disables_that_field_without_removing_it() {
        // The field stays in the list — that is the point of `0` over deleting
        // the entry — but resolves to no schedule at all.
        let cfg = resolve(
            "",
            "sync:\n  interval_secs: 5\n  fields:\n    - RUNNING_STATE\n    - name: FIRMWARE\n      interval_secs: 0\n",
        );
        assert_eq!(
            schedule(&cfg),
            [("RUNNING_STATE", Some(5)), ("FIRMWARE", None)]
        );
    }

    #[test]
    fn a_zero_default_disables_every_field_that_inherits_it() {
        // `0` is not special-cased before the layering, so it falls through the
        // layers like any other value: off by default, on where named.
        let cfg = resolve(
            "",
            "sync:\n  interval_secs: 0\n  fields:\n    - FIRMWARE\n    - name: RUNNING_STATE\n      interval_secs: 5\n",
        );
        assert_eq!(cfg.sync.default_interval, None);
        assert_eq!(
            schedule(&cfg),
            [("FIRMWARE", None), ("RUNNING_STATE", Some(5))]
        );
    }

    #[test]
    fn a_field_may_re_enable_itself_above_a_zero_default() {
        // The inverse of the case above: an explicit interval beats an inherited
        // *never*, so `0` in `[sync]` is an opt-in switch rather than a veto.
        let cfg = resolve(
            "",
            "sync:\n  interval_secs: 0\n  fields:\n    - name: RUNNING_STATE\n      interval_secs: 5\n",
        );
        assert_eq!(schedule(&cfg), [("RUNNING_STATE", Some(5))]);
    }

    #[test]
    fn an_empty_config_resolves_entirely_to_built_in_defaults() {
        let cfg = resolve("", "{}");
        assert_eq!(
            cfg,
            ServerConfig {
                inventory: InventoryConfig {
                    config_path: PathBuf::from(DEFAULT_DEVICES_CONFIG_PATH),
                    runtime_config_path: None,
                },
                intent_relay: IntentRelayConfig {
                    poll: Duration::from_millis(DEFAULT_INTENT_RELAY_POLL_MS),
                    max_attempts: DEFAULT_MAX_ATTEMPTS,
                },
                sync: SyncConfig {
                    default_interval: Some(Duration::from_secs(DEFAULT_INTERVAL_SECS)),
                    fields: built_in_fields(Some(Duration::from_secs(DEFAULT_INTERVAL_SECS))),
                },
                store: StoreConfig {
                    retain: Retention::Age(Duration::from_secs(DEFAULT_RETAIN_SECS)),
                    cleanup: Some(Duration::from_secs(DEFAULT_CLEANUP_INTERVAL_SECS)),
                    max_memory: Some(DEFAULT_MAX_MEMORY_BYTES),
                    cleanup_on_remove: false,
                },
                http: HttpConfig {
                    host: DEFAULT_HOST.to_owned(),
                    port: DEFAULT_PORT,
                    socket: None,
                },
            }
        );
    }

    #[test]
    fn a_partial_sync_section_is_accepted() {
        // The section's own fields are independently optional, so naming only
        // `interval_secs` does not force the caller to restate `fields`.
        let cfg = resolve("", "sync:\n  interval_secs: 1\n");
        assert_eq!(cfg.sync.default_interval, Some(Duration::from_secs(1)));
        // ...and the built-in field list picks up the interval that was named.
        assert_eq!(
            cfg.sync.fields,
            built_in_fields(Some(Duration::from_secs(1)))
        );
    }

    // ---- the intent relay section ----------------------------------------

    #[test]
    fn the_intent_relay_section_is_read() {
        let cfg = resolve("", "intent_relay:\n  poll_ms: 50\n  max_attempts: 7\n");
        assert_eq!(
            cfg.intent_relay,
            IntentRelayConfig {
                poll: Duration::from_millis(50),
                max_attempts: 7,
            }
        );
    }

    #[test]
    fn a_partial_intent_relay_section_is_accepted() {
        let cfg = resolve("", "intent_relay:\n  max_attempts: 1\n");
        assert_eq!(cfg.intent_relay.max_attempts, 1);
        assert_eq!(
            cfg.intent_relay.poll,
            Duration::from_millis(DEFAULT_INTENT_RELAY_POLL_MS)
        );
    }

    /// Unlike `sync`'s `interval_secs`, a zero here is not "never". A relay that
    /// never drains would accept writes and perform none of them, and a zero
    /// period panics `tokio::time::interval` — so it is read as "as fast as
    /// possible" rather than taking the process down at startup.
    #[test]
    fn a_zero_poll_is_a_floor_rather_than_a_never() {
        let cfg = resolve("", "intent_relay:\n  poll_ms: 0\n");
        assert_eq!(cfg.intent_relay.poll, Duration::from_millis(1));
    }

    /// The section is reachable through the environment like every other key,
    /// which is what a container deployment sets it with.
    #[test]
    fn the_intent_relay_section_can_be_set_from_the_environment() {
        let cfg = resolve_env(
            "",
            "{}",
            &[("SISMATIC_SERVER__INTENT_RELAY__POLL_MS", "75")],
        );
        assert_eq!(cfg.intent_relay.poll, Duration::from_millis(75));
    }

    /// `deny_unknown_fields` covers the new section too, so a typo is a startup
    /// error rather than a default silently standing.
    #[test]
    fn a_misspelled_intent_relay_key_is_an_error() {
        let err = try_raw("intent_relay:\n  pollms: 50\n", &[]).unwrap_err();
        assert!(
            err.to_string().contains("pollms"),
            "expected the unknown key named, got: {err}"
        );
    }

    // ---- the store section -----------------------------------------------

    #[test]
    fn an_absent_store_section_is_bounded_anyway() {
        // The property that makes this adapter shippable: a config written
        // before `[store]` existed — or by someone who never opened this page —
        // still gets a cap. Unbounded is a thing you now have to ask for.
        let cfg = resolve("", "{}");
        assert_eq!(
            cfg.store.max_memory,
            Some(DEFAULT_MAX_MEMORY_BYTES),
            "the default must be a bound, not the absence of one"
        );
        assert!(cfg.store.cleanup.is_some(), "and something must enforce it");
    }

    #[test]
    fn the_store_section_is_read_in_its_natural_spellings() {
        let cfg = resolve(
            "",
            "store:\n  retain: 30d\n  cleanup_interval: 1h\n  max_memory: 512MiB\n",
        );
        assert_eq!(
            cfg.store,
            StoreConfig {
                retain: Retention::Age(Duration::from_secs(30 * 86_400)),
                cleanup: Some(Duration::from_secs(3_600)),
                max_memory: Some(512 * 1024 * 1024),
                cleanup_on_remove: false,
            }
        );
    }

    #[test]
    fn a_multi_term_retention_is_summed() {
        let cfg = resolve("", "store:\n  retain: 1w 3d 12h\n");
        assert_eq!(
            cfg.store.retain,
            Retention::Age(Duration::from_secs(10 * 86_400 + 12 * 3_600))
        );
    }

    #[test]
    fn a_retention_may_be_a_fixed_instant() {
        let cfg = resolve("", "store:\n  retain: '2026-01-01T00:00:00Z'\n");
        assert_eq!(
            cfg.store.retain,
            Retention::Since(Timestamp("2026-01-01T00:00:00.000Z".into()))
        );
    }

    #[test]
    fn a_retention_may_be_a_bare_date() {
        // The form an operator actually has when they pin a floor, and the one
        // YAML is most likely to hand over unquoted.
        let cfg = resolve("", "store:\n  retain: 2026-01-01\n");
        assert_eq!(
            cfg.store.retain,
            Retention::Since(Timestamp("2026-01-01T00:00:00.000Z".into()))
        );
    }

    #[test]
    fn a_retention_may_opt_out() {
        let cfg = resolve("", "store:\n  retain: forever\n");
        assert_eq!(cfg.store.retain, Retention::Forever);
        // ...case-insensitively, since the word is prose rather than an
        // identifier.
        assert_eq!(
            resolve("", "store:\n  retain: Forever\n").store.retain,
            Retention::Forever
        );
    }

    #[test]
    fn a_zero_retention_is_refused_rather_than_guessed() {
        // The one place `[store]` breaks the document's `0`-means-off rule. Read
        // as "off" it keeps everything; read literally it keeps nothing; the two
        // are opposite and one of them is the unbounded growth this section
        // exists to prevent.
        let err = try_raw("store:\n  retain: 0\n", &[]).unwrap_err();
        assert!(err.to_string().contains("forever"), "got: {err}");

        // ...including when it is spelled with a unit.
        assert!(try_raw("store:\n  retain: 0s\n", &[]).is_err());
    }

    #[test]
    fn a_partial_store_section_is_accepted() {
        // Each key is independently optional, so capping memory does not force
        // an operator to restate a retention window they were happy with.
        let cfg = resolve("", "store:\n  max_memory: 1GiB\n");
        assert_eq!(cfg.store.max_memory, Some(1024 * 1024 * 1024));
        assert_eq!(
            cfg.store.retain,
            Retention::Age(Duration::from_secs(DEFAULT_RETAIN_SECS))
        );
        assert_eq!(
            cfg.store.cleanup,
            Some(Duration::from_secs(DEFAULT_CLEANUP_INTERVAL_SECS))
        );
    }

    #[test]
    fn integers_are_seconds_and_bytes() {
        // The spelling the rest of the document uses, and the one the
        // environment produces on its own — so it has to mean the obvious thing
        // rather than being a parse error.
        let cfg = resolve(
            "",
            "store:\n  retain: 3600\n  cleanup_interval: 60\n  max_memory: 1048576\n",
        );
        assert_eq!(cfg.store.retain, Retention::Age(Duration::from_secs(3_600)));
        assert_eq!(cfg.store.cleanup, Some(Duration::from_secs(60)));
        assert_eq!(cfg.store.max_memory, Some(1_048_576));
    }

    #[test]
    fn the_disable_sentinels_resolve_to_none() {
        // `0` and the word are one value by the time they get here, which is
        // what keeps the two spellings from drifting apart.
        for text in [
            "store:\n  cleanup_interval: 0\n  max_memory: 0\n",
            "store:\n  cleanup_interval: never\n  max_memory: unlimited\n",
        ] {
            let cfg = resolve("", text);
            assert_eq!(cfg.store.cleanup, None, "for: {text}");
            assert_eq!(cfg.store.max_memory, None, "for: {text}");
        }
    }

    #[test]
    fn a_sub_second_cleanup_interval_is_not_read_as_never() {
        // The case truncating to seconds would get exactly backwards: an
        // ill-advised interval is still an interval, and silently disabling the
        // sweeper is the one outcome it must not produce.
        let cfg = resolve("", "store:\n  cleanup_interval: 500ms\n");
        assert_eq!(cfg.store.cleanup, Some(Duration::from_millis(500)));
    }

    #[test]
    fn the_store_section_is_reachable_from_the_environment() {
        // Every key by the one derivation rule, in the word spellings — which
        // is the interesting half, because `config`'s type-guessing sees these
        // as strings and the numeric spellings as integers.
        let cfg = resolve_env(
            "",
            "{}",
            &[
                ("SISMATIC_SERVER__STORE__RETAIN", "7d"),
                ("SISMATIC_SERVER__STORE__CLEANUP_INTERVAL", "10min"),
                ("SISMATIC_SERVER__STORE__MAX_MEMORY", "2GiB"),
            ],
        );
        assert_eq!(
            cfg.store,
            StoreConfig {
                retain: Retention::Age(Duration::from_secs(7 * 86_400)),
                cleanup: Some(Duration::from_secs(600)),
                max_memory: Some(2 * 1024 * 1024 * 1024),
                cleanup_on_remove: false,
            }
        );
    }

    #[test]
    fn the_numeric_spellings_survive_the_environment_too() {
        // The path `try_parsing` changes: these arrive as integers rather than
        // strings, which a string-only deserializer would reject outright.
        let cfg = resolve_env(
            "",
            "store:\n  retain: 30d\n  max_memory: 512MiB\n",
            &[
                ("SISMATIC_SERVER__STORE__RETAIN", "3600"),
                ("SISMATIC_SERVER__STORE__MAX_MEMORY", "0"),
            ],
        );
        assert_eq!(cfg.store.retain, Retention::Age(Duration::from_secs(3_600)));
        assert_eq!(cfg.store.max_memory, None);
    }

    #[test]
    fn an_environment_variable_beats_the_file_inside_the_store_section() {
        let cfg = resolve_env(
            "",
            "store:\n  retain: 30d\n  max_memory: 512MiB\n",
            &[("SISMATIC_SERVER__STORE__RETAIN", "1h")],
        );
        assert_eq!(cfg.store.retain, Retention::Age(Duration::from_secs(3_600)));
        // ...and says nothing about the key beside it: tables merge.
        assert_eq!(cfg.store.max_memory, Some(512 * 1024 * 1024));
    }

    #[test]
    fn a_misspelled_store_key_is_an_error() {
        let err = try_raw("store:\n  max_memmory: 512MiB\n", &[]).unwrap_err();
        assert!(
            err.to_string().contains("max_memmory"),
            "expected the unknown key named, got: {err}"
        );
    }

    #[test]
    fn an_unparseable_retention_names_both_forms_it_could_have_taken() {
        // The reason `Retention` hand-rolls its deserializer: an untagged enum
        // would report "data did not match any variant" and leave the operator
        // to guess which of the three spellings they were closest to.
        let err = try_raw("store:\n  retain: last tuesday\n", &[])
            .unwrap_err()
            .to_string();
        assert!(err.contains("last tuesday"), "got: {err}");
        assert!(err.contains("30d"), "the duration form, got: {err}");
        assert!(err.contains("2026-01-01"), "the instant form, got: {err}");
    }

    #[test]
    fn an_unparseable_size_names_itself() {
        let err = try_raw("store:\n  max_memory: plenty\n", &[])
            .unwrap_err()
            .to_string();
        assert!(err.contains("plenty"), "got: {err}");
        assert!(err.contains("512MiB"), "and a good one, got: {err}");
    }

    #[test]
    fn a_negative_size_is_rejected_rather_than_wrapping() {
        // `u64::try_from` on a negative is the difference between "refuse" and
        // "a budget of eighteen exabytes", which is a cap that does nothing.
        let err = try_raw("store:\n  max_memory: -1\n", &[])
            .unwrap_err()
            .to_string();
        assert!(err.contains("negative"), "got: {err}");
    }

    /// The overrides an operator who typed every flag would produce.
    fn overrides(inventory_config_path: &str, host: &str, port: u16) -> Overrides {
        Overrides {
            inventory_config_path: Some(PathBuf::from(inventory_config_path)),
            host: Some(host.to_owned()),
            port: Some(port),
            socket: None,
        }
    }

    #[test]
    fn a_command_line_override_beats_every_layer_of_the_file() {
        let cfg = resolve(
            "",
            "inventory:\n  config_path: from-the-file.toml\nhttp:\n  host: 0.0.0.0\n  port: 9999\n",
        )
        .with_overrides(overrides("/srv/typed.toml", "::1", 3000));

        assert_eq!(cfg.inventory.config_path, PathBuf::from("/srv/typed.toml"));
        assert_eq!(cfg.http.host, "::1");
        assert_eq!(cfg.http.port, 3000);
    }

    #[test]
    fn an_unnamed_override_leaves_the_resolved_value_alone() {
        // The half-named case is the one worth pinning: `--port` must not drag
        // the built-in host along behind it and clobber what the file said, and
        // must leave the sections it says nothing about entirely alone.
        let resolved = resolve(
            "",
            "inventory:\n  config_path: from-the-file.toml\nhttp:\n  host: 0.0.0.0\n  port: 9999\n",
        );
        let cfg = resolved.clone().with_overrides(Overrides {
            port: Some(3000),
            ..Overrides::default()
        });

        assert_eq!(cfg.http.port, 3000);
        assert_eq!(cfg.http.host, "0.0.0.0");
        assert_eq!(cfg.inventory.config_path, resolved.inventory.config_path);
        assert_eq!(cfg.sync, resolved.sync);
    }

    #[test]
    fn overriding_nothing_is_the_identity() {
        // The property that makes one override step safe to apply
        // unconditionally: the composition root never has to ask whether the
        // operator typed anything before calling it.
        let cfg = resolve(
            "",
            "inventory:\n  config_path: from-the-file.toml\nhttp:\n  host: 0.0.0.0\n  port: 9999\n",
        );
        assert_eq!(cfg.clone().with_overrides(Overrides::default()), cfg);
    }

    #[test]
    fn a_command_line_path_is_not_anchored_to_the_config_directory() {
        // The one asymmetry worth stating in a test rather than only in prose:
        // the same relative path means different things by the route it took.
        // A document travels with the deployment, so its path anchors to the
        // config's directory; a flag travels with the operator, so its path is
        // theirs to resolve against the working directory they typed it in.
        let resolved = resolve(
            "/etc/sismatic",
            "inventory:\n  config_path: inventory.toml\n",
        );
        assert_eq!(
            resolved.inventory.config_path,
            PathBuf::from("/etc/sismatic/inventory.toml")
        );

        let cfg = resolved.with_overrides(Overrides {
            inventory_config_path: Some(PathBuf::from("inventory.toml")),
            ..Overrides::default()
        });
        assert_eq!(cfg.inventory.config_path, PathBuf::from("inventory.toml"));
    }

    #[test]
    fn applying_two_override_sets_is_applying_their_merge() {
        // `with_overrides` is a monoid homomorphism from `Overrides` under
        // left-biased choice into endomorphisms under composition. Practically:
        // a future second source of overrides can be merged in first or applied
        // second, and neither ordering re-derives the precedence rule.
        let cfg = resolve("", "http:\n  host: 0.0.0.0\n  port: 9999\n");
        let inner = Overrides {
            host: Some("::1".to_owned()),
            ..Overrides::default()
        };
        let outer = Overrides {
            port: Some(3000),
            ..Overrides::default()
        };

        let sequential = cfg
            .clone()
            .with_overrides(inner.clone())
            .with_overrides(outer.clone());
        let merged = cfg.with_overrides(Overrides {
            inventory_config_path: outer.inventory_config_path.or(inner.inventory_config_path),
            host: outer.host.or(inner.host),
            port: outer.port.or(inner.port),
            socket: outer.socket.or(inner.socket),
        });
        assert_eq!(sequential, merged);
    }

    #[test]
    fn an_environment_variable_beats_the_file_at_the_key_it_names() {
        let cfg = resolve_env(
            "",
            "http:\n  host: 0.0.0.0\n  port: 9999\n",
            &[("SISMATIC_SERVER__HTTP__PORT", "1234")],
        );
        assert_eq!(cfg.http.port, 1234);
        // ...and says nothing about the key beside it: the two live in one
        // table, and tables merge rather than overwrite.
        assert_eq!(cfg.http.host, "0.0.0.0");
    }

    #[test]
    fn every_section_is_reachable_by_its_key_path() {
        // The property that makes the scheme worth adopting: one derivation rule
        // — `SISMATIC_SERVER__` + the path, upper-cased — reaches a nested key,
        // and a list alike, with nothing per-key written down anywhere in this
        // crate.
        let cfg = resolve_env(
            "",
            "{}",
            &[
                ("SISMATIC_SERVER__INVENTORY__CONFIG_PATH", "/srv/pool.toml"),
                ("SISMATIC_SERVER__SYNC__INTERVAL_SECS", "5"),
                ("SISMATIC_SERVER__HTTP__HOST", "0.0.0.0"),
                ("SISMATIC_SERVER__HTTP__PORT", "9000"),
                // A list key, which needs `list_separator` to be reachable at all.
                ("SISMATIC_SERVER__SYNC__FIELDS", "FIRMWARE,UNIT_NAME"),
            ],
        );
        assert_eq!(cfg.inventory.config_path, PathBuf::from("/srv/pool.toml"));
        assert_eq!(cfg.sync.default_interval, Some(Duration::from_secs(5)));
        assert_eq!(cfg.http.host, "0.0.0.0");
        assert_eq!(cfg.http.port, 9000);
        assert_eq!(
            schedule(&cfg),
            [("FIRMWARE", Some(5)), ("UNIT_NAME", Some(5))]
        );
    }

    #[test]
    fn a_relative_path_from_the_environment_is_anchored_like_one_from_the_file() {
        // It lands in the same key, so it resolves by the same rule — there is
        // no second anchoring policy for values that arrived by another route.
        let cfg = resolve_env(
            "/etc/sismatic",
            "{}",
            &[("SISMATIC_SERVER__INVENTORY__CONFIG_PATH", "inventory.toml")],
        );
        assert_eq!(
            cfg.inventory.config_path,
            PathBuf::from("/etc/sismatic/inventory.toml")
        );
    }

    #[test]
    fn a_field_list_from_the_environment_replaces_the_file_s() {
        // Lists overwrite where tables merge, so this is a replacement and not
        // an append — the config below contributes no field at all.
        let cfg = resolve_env(
            "",
            "sync:\n  interval_secs: 5\n  fields: [UNIT_NAME]\n",
            &[("SISMATIC_SERVER__SYNC__FIELDS", "RUNNING_STATE,FIRMWARE")],
        );
        assert_eq!(
            schedule(&cfg),
            [("RUNNING_STATE", Some(5)), ("FIRMWARE", Some(5))]
        );
    }

    #[test]
    fn a_one_element_field_list_is_still_a_list() {
        // The case a naive split would get wrong by producing a bare string,
        // which `fields` could not accept at all.
        let cfg = resolve_env("", "{}", &[("SISMATIC_SERVER__SYNC__FIELDS", "FIRMWARE")]);
        assert_eq!(schedule(&cfg), [("FIRMWARE", Some(DEFAULT_INTERVAL_SECS))]);
    }

    #[test]
    fn the_wildcard_survives_the_environment_intact() {
        let cfg = resolve_env(
            "",
            "sync:\n  interval_secs: 300\n",
            &[("SISMATIC_SERVER__SYNC__FIELDS", ALL_FIELDS)],
        );
        assert_eq!(cfg.sync.fields.len(), Query::ALL.len());
        assert_eq!(interval_of(&cfg, "FIRMWARE"), Some(Some(300)));
    }

    #[test]
    fn the_never_sentinel_survives_the_environment_intact() {
        // `0` is decoded after the merge like any other value, so the
        // environment inherits the sentinel without knowing about it.
        let cfg = resolve_env(
            "",
            "sync:\n  interval_secs: 5\n  fields: [FIRMWARE]\n",
            &[("SISMATIC_SERVER__SYNC__INTERVAL_SECS", "0")],
        );
        assert_eq!(cfg.sync.default_interval, None);
        assert_eq!(schedule(&cfg), [("FIRMWARE", None)]);
    }

    #[test]
    fn an_empty_variable_reads_as_unset_rather_than_as_an_empty_value() {
        // What an unset shell expansion and a bare systemd `Environment=` both
        // produce. Overriding a good host with `""` would fail at bind time,
        // far from the cause.
        let cfg = resolve_env(
            "",
            "http:\n  host: 0.0.0.0\n",
            &[("SISMATIC_SERVER__HTTP__HOST", "")],
        );
        assert_eq!(cfg.http.host, "0.0.0.0");
    }

    /// [`inventory_origins`] over config text, an environment, and an optional flag.
    fn origins(text: &str, vars: &[(&str, &str)], flag: Option<&str>) -> InventoryOrigins {
        inventory_origins(
            config::File::from_str(text, config::FileFormat::Yaml),
            &env(vars),
            &Overrides {
                inventory_config_path: flag.map(PathBuf::from),
                ..Overrides::default()
            },
        )
        .expect("origins")
    }

    #[test]
    fn inventory_origins_follow_the_precedence_the_loader_applies() {
        let file = "inventory:\n  config_path: a.toml\n  runtime_config_path: s.toml\n";
        let var = env_var(INVENTORY_CONFIG_PATH_KEY);
        let state_var = env_var(INVENTORY_RUNTIME_CONFIG_PATH_KEY);

        assert_eq!(
            origins("", &[], None),
            InventoryOrigins {
                config_path: Origin::Default,
                runtime_config_path: Origin::Default,
            }
        );
        assert_eq!(
            origins(file, &[], None),
            InventoryOrigins {
                config_path: Origin::File,
                runtime_config_path: Origin::File,
            }
        );
        assert_eq!(
            origins(file, &[(&var, "b.toml"), (&state_var, "t.toml")], None),
            InventoryOrigins {
                config_path: Origin::Environment,
                runtime_config_path: Origin::Environment,
            }
        );
        assert_eq!(
            origins(file, &[(&var, "b.toml")], Some("c.toml")).config_path,
            Origin::Flag
        );
    }

    #[test]
    fn an_empty_variable_is_not_reported_as_the_origin() {
        // `ignore_empty` drops it from the merge, so it must not be credited here.
        let var = env_var(INVENTORY_CONFIG_PATH_KEY);
        assert_eq!(
            origins("inventory:\n  config_path: a.toml\n", &[(&var, "")], None).config_path,
            Origin::File
        );
    }

    #[test]
    fn env_var_spells_the_variable_the_loader_reads() {
        assert_eq!(
            env_var(INVENTORY_CONFIG_PATH_KEY),
            "SISMATIC_SERVER__INVENTORY__CONFIG_PATH"
        );
        assert_eq!(env_var(ENV_CONFIG_PATH_KEY), CONFIG_PATH_ENV);
    }

    #[test]
    fn env_var_names_agree() {
        // The one name spelled twice: `CONFIG_PATH_ENV` is what the composition
        // root reads, `ENV_CONFIG_PATH_KEY` is what this module drops, and they
        // have to be the same variable. Derived here rather than concatenated at
        // the definition so `CONFIG_PATH_ENV` stays a literal an operator can
        // grep for.
        assert_eq!(
            CONFIG_PATH_ENV,
            format!(
                "{ENV_PREFIX}{ENV_SEPARATOR}{}",
                ENV_CONFIG_PATH_KEY.to_uppercase()
            )
        );
    }

    #[test]
    fn the_config_path_variable_is_not_a_document_key() {
        // It shares the namespace with every other variable — that is the point
        // of the naming — but it chose the file rather than saying anything
        // about its contents. Left in the document it would be an unknown field,
        // so the variable that picked the config would abort reading it.
        let cfg = resolve_env(
            "",
            "http:\n  port: 9999\n",
            &[(CONFIG_PATH_ENV, "/etc/sismatic/configuration.yaml")],
        );
        assert_eq!(cfg.http.port, 9999);
    }

    #[test]
    fn a_config_key_written_in_the_file_is_still_rejected() {
        // The other half of dropping it in the *source*: `config` never became a
        // real field, so a document naming another document is still the typo it
        // almost certainly is.
        let err = try_raw("config: other.yaml\n", &[]).unwrap_err();
        assert!(
            err.to_string().contains("config"),
            "expected the unknown key in the error, got: {err}"
        );
    }

    #[test]
    fn an_unrelated_variable_is_left_alone() {
        let cfg = resolve_env(
            "",
            "{}",
            &[
                ("PATH", "/usr/bin"),
                ("HOME", "/root"),
                // Including one that shares the prefix but not the separator:
                // the namespace this source claims is `SISMATIC_SERVER__`, so a
                // sibling binary's variables cannot leak into this document.
                ("SISMATIC_WEB__HTTP__PORT", "1234"),
            ],
        );
        assert_eq!(cfg.http.port, DEFAULT_PORT);
    }

    #[test]
    fn a_misspelled_variable_is_rejected_by_name() {
        // `deny_unknown_fields` reaches the environment exactly as it reaches
        // the file, so a typo is a startup error rather than a setting that
        // silently did nothing.
        let err = try_raw("{}", &[("SISMATIC_SERVER__HTTP__PROT", "1234")]).unwrap_err();
        assert!(
            err.to_string().contains("prot"),
            "expected the unknown key in the error, got: {err}"
        );
    }

    #[test]
    fn a_variable_that_is_not_the_key_s_type_is_rejected() {
        let err = try_raw("{}", &[("SISMATIC_SERVER__HTTP__PORT", "not-a-port")]).unwrap_err();
        assert!(
            err.to_string().contains("port"),
            "expected the offending key in the error, got: {err}"
        );
    }

    #[test]
    fn a_command_line_override_beats_the_environment_too() {
        // The top of the whole stack: flag, then variable, then file, then
        // built-in. The flag is folded in outside the resolver, so this is the
        // test that the two mechanisms compose in the stated order.
        let cfg = resolve_env(
            "",
            "http:\n  host: 0.0.0.0\n  port: 9999\n",
            &[
                ("SISMATIC_SERVER__HTTP__HOST", "10.0.0.1"),
                ("SISMATIC_SERVER__HTTP__PORT", "1234"),
            ],
        );
        assert_eq!((cfg.http.host.as_str(), cfg.http.port), ("10.0.0.1", 1234));

        let cfg = cfg.with_overrides(Overrides {
            host: Some("::1".to_owned()),
            ..Overrides::default()
        });
        assert_eq!(cfg.http.host, "::1");
        // ...and a flag the operator did not type leaves the variable standing.
        assert_eq!(cfg.http.port, 1234);
    }

    #[test]
    fn a_misspelled_key_inside_a_field_table_is_rejected_by_name() {
        // The point of hand-rolling `RawField`'s `Deserialize`: an untagged enum
        // would report only "data did not match any variant" and lose the key.
        let err = try_raw(
            "sync:\n  fields:\n    - name: FIRMWARE\n      intervl_secs: 3600\n",
            &[],
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("intervl_secs"),
            "expected the unknown key in the error, got: {err}"
        );
    }

    #[test]
    fn a_field_table_missing_its_name_is_rejected() {
        let err = try_raw("sync:\n  fields:\n    - interval_secs: 3600\n", &[]).unwrap_err();
        assert!(
            err.to_string().contains("name"),
            "expected the missing key in the error, got: {err}"
        );
    }

    #[test]
    fn a_misspelled_field_is_rejected_rather_than_ignored() {
        let err = try_raw("devices_config_pth: inventory.toml\n", &[]).unwrap_err();
        assert!(
            err.to_string().contains("devices_config_pth"),
            "expected the unknown key in the error, got: {err}"
        );
    }

    // ---- the live surface -------------------------------------------------

    /// Fold `json` onto the config `text` resolves to — the shape every patch
    /// assertion below reads in, and the one that keeps them stating a request
    /// the way a caller would send it rather than a struct literal.
    fn patch(text: &str, json: &str) -> Result<ServerConfig, PatchError> {
        let current = resolve("/etc/sismatic", text);
        let patch: ConfigPatch = serde_json::from_str(json).expect("a well-formed patch");
        patched(&current, &patch)
    }

    fn applied(text: &str, json: &str) -> ServerConfig {
        patch(text, json).expect("the patch should have applied")
    }

    /// The round trip the whole scope rests on: what `GET /v1/config` returns is
    /// a patch, and applying it changes nothing.
    ///
    /// Stated over the *resolved config* rather than over the JSON, because that
    /// is the property that matters — a document that deserialized as a patch
    /// and then moved a setting would be worse than one that failed to
    /// deserialize at all. It is also the path a reload takes in production:
    /// `dynamic::LiveSettings::reload` folds the file on as
    /// `document(&loaded).as_patch()`, so a rendering that did not read back as
    /// itself would make every reload a change.
    #[test]
    fn a_document_applied_to_its_own_config_changes_nothing() {
        // Every form each setting has, since the rendering is per-form: a
        // rolling window and a fixed floor and `forever`, a disabled field and
        // an enabled one, a byte budget that is a whole unit and one that is
        // not.
        for text in [
            "{}",
            "sync:\n  interval_secs: 300\n  fields:\n    - '*'\n    - name: RUNNING_STATE\n      interval_secs: 5\n    - name: MAC_ADDRESS\n      interval_secs: 0\n",
            "store:\n  retain: forever\n  cleanup_interval: never\n  max_memory: unlimited\n",
            "store:\n  retain: '2026-01-01T00:00:00Z'\n  cleanup_interval: 500ms\n  max_memory: 1234567\n",
            "store:\n  retain: 1w 3d 12h\n  max_memory: 2GiB\n",
            "intent_relay:\n  poll_ms: 1\n  max_attempts: 1\n",
            "sync:\n  interval_secs: 0\n  fields: [FIRMWARE]\n",
        ] {
            let current = resolve("/etc/sismatic", text);
            let round_tripped = patched(&current, &document(&current).as_patch())
                .unwrap_or_else(|err| panic!("the document was refused: {err}\nfor: {text}"));

            assert_eq!(round_tripped, current, "for: {text}");
        }
    }

    /// ...and the same document over the wire, since a value that survives the
    /// types and not `serde_json` is a value that survives nothing.
    #[test]
    fn a_document_survives_the_wire_on_the_way_back_in() {
        let current = resolve(
            "/etc/sismatic",
            "store:\n  retain: 30d\n  max_memory: 512MiB\n",
        );

        let json = serde_json::to_string(&document(&current)).expect("serializing");
        let patch: ConfigPatch = serde_json::from_str(&json).expect("the document is a patch");

        assert_eq!(patched(&current, &patch).expect("applying"), current);
    }

    #[test]
    fn an_empty_patch_changes_nothing() {
        let current = resolve("/etc/sismatic", "sync:\n  interval_secs: 5\n");
        assert_eq!(patched(&current, &ConfigPatch::default()).unwrap(), current);
    }

    /// A patch touches what it names and nothing else — the property that makes
    /// a read-modify-write cycle safe to script.
    #[test]
    fn a_patch_leaves_every_setting_it_does_not_name() {
        let text = "sync:\n  interval_secs: 5\n  fields: [FIRMWARE]\nstore:\n  retain: 30d\n";
        let before = resolve("/etc/sismatic", text);

        let after = applied(text, r#"{"intent_relay":{"poll_ms":50}}"#);

        assert_eq!(after.intent_relay.poll, Duration::from_millis(50));
        assert_eq!(after.sync, before.sync);
        assert_eq!(after.store, before.store);
        assert_eq!(after.http, before.http);
    }

    // ---- the schedule, and its three ways of composing ---------------------

    #[test]
    fn a_stated_field_list_replaces_the_schedule() {
        let after = applied(
            "sync:\n  interval_secs: 30\n  fields: [FIRMWARE]\n",
            r#"{"sync":{"fields":[{"name":"RUNNING_STATE","interval_secs":5}]}}"#,
        );

        assert_eq!(schedule(&after), [("RUNNING_STATE", Some(5))]);
    }

    #[test]
    fn a_stated_field_without_an_interval_inherits() {
        // The file's rule, over the wire: `interval_secs` absent means inherit,
        // and what it inherits is the default this same patch names.
        let after = applied(
            "sync:\n  interval_secs: 30\n  fields: [FIRMWARE]\n",
            r#"{"sync":{"interval_secs":60,"fields":[{"name":"FIRMWARE"}]}}"#,
        );

        assert_eq!(schedule(&after), [("FIRMWARE", Some(60))]);
    }

    #[test]
    fn an_interval_alone_re_times_every_field_that_is_scheduled() {
        // The middle case, and the reason `interval_secs` is worth having on its
        // own: "poll everything every sixty seconds" is one key rather than a
        // restatement of the whole list.
        let after = applied(
            "sync:\n  interval_secs: 30\n  fields:\n    - RUNNING_STATE\n    - name: FIRMWARE\n      interval_secs: 3600\n",
            r#"{"sync":{"interval_secs":60}}"#,
        );

        assert_eq!(
            schedule(&after),
            [("RUNNING_STATE", Some(60)), ("FIRMWARE", Some(60))],
            "an interval named alone re-times the pinned fields too"
        );
    }

    #[test]
    fn a_sync_section_naming_neither_key_changes_nothing() {
        let text = "sync:\n  interval_secs: 30\n  fields: [FIRMWARE]\n";
        let before = resolve("/etc/sismatic", text);
        assert_eq!(applied(text, r#"{"sync":{}}"#).sync, before.sync);
    }

    #[test]
    fn a_zero_interval_switches_a_field_off_over_the_wire_too() {
        let after = applied(
            "sync:\n  fields: [FIRMWARE]\n",
            r#"{"sync":{"fields":[{"name":"FIRMWARE","interval_secs":0}]}}"#,
        );

        assert_eq!(schedule(&after), [("FIRMWARE", None)]);
    }

    #[test]
    fn the_wildcard_works_over_the_wire_exactly_as_it_does_in_the_file() {
        // The whole reason a patched schedule goes through `resolve_fields`: one
        // expansion, one set of precedence rules, two ways in.
        let after = applied(
            "sync:\n  fields: [FIRMWARE]\n",
            r#"{"sync":{"interval_secs":300,"fields":[{"name":"*"},{"name":"RUNNING_STATE","interval_secs":5}]}}"#,
        );

        assert_eq!(after.sync.fields.len(), Query::ALL.len());
        assert_eq!(interval_of(&after, "RUNNING_STATE"), Some(Some(5)));
        assert_eq!(interval_of(&after, "FIRMWARE"), Some(Some(300)));
    }

    #[test]
    fn a_field_may_be_named_by_a_synonym_and_comes_back_canonical() {
        // `core` accepts these spellings, so refusing them here would make the
        // API stricter than the thing it configures. What comes back is the name
        // `GET /v1/reads` publishes, which is what keeps one field from
        // occupying two entries of one schedule.
        let after = applied(
            "sync:\n  fields: [FIRMWARE]\n",
            r#"{"sync":{"fields":[{"name":"running-state","interval_secs":5},{"name":"RUNNING_STATE","interval_secs":7}]}}"#,
        );

        assert_eq!(
            schedule(&after),
            [("RUNNING_STATE", Some(7))],
            "two spellings of one field are one field, and the last wins"
        );
    }

    #[test]
    fn a_field_that_is_not_in_the_catalog_is_refused() {
        // The one validation the config file does not do. Over the wire there is
        // someone waiting for the answer, so a typo is a refusal rather than a
        // `200` and a schedule with a hole in it.
        let err = patch(
            "{}",
            r#"{"sync":{"fields":[{"name":"FIRMWAR","interval_secs":5}]}}"#,
        )
        .expect_err("an unknown field should be refused");

        assert!(
            matches!(err, PatchError::Malformed(ref msg)
                if msg.contains("FIRMWAR") && msg.contains("/v1/reads")),
            "the refusal should name the text and where the names are listed, got: {err}"
        );
    }

    // ---- the store section over the wire -----------------------------------

    #[test]
    fn the_store_reads_the_same_spellings_the_file_does() {
        let after = applied(
            "{}",
            r#"{"store":{"retain":"30d","cleanup_interval":"1h","max_memory":"512MiB"}}"#,
        );

        assert_eq!(
            after.store,
            StoreConfig {
                retain: Retention::Age(Duration::from_secs(30 * 86_400)),
                cleanup: Some(Duration::from_secs(3_600)),
                max_memory: Some(512 * 1024 * 1024),
                cleanup_on_remove: false,
            }
        );
    }

    #[test]
    fn the_words_that_switch_a_bound_off_work_over_the_wire() {
        let after = applied(
            "{}",
            r#"{"store":{"retain":"forever","cleanup_interval":"never","max_memory":"unlimited"}}"#,
        );

        assert_eq!(after.store.retain, Retention::Forever);
        assert_eq!(after.store.cleanup, None);
        assert_eq!(after.store.max_memory, None);
    }

    #[test]
    fn a_value_that_cannot_be_read_names_its_key_and_its_text() {
        // The message is the config file's own — the same visitor produced it —
        // so an operator gets the spellings that would have worked rather than a
        // serde type error.
        let err = patch("{}", r#"{"store":{"retain":"5 fortnights"}}"#)
            .expect_err("an unreadable duration should be refused");

        assert!(
            matches!(err, PatchError::Malformed(ref msg)
                if msg.contains("store.retain") && msg.contains("fortnights")),
            "got: {err}"
        );
    }

    #[test]
    fn the_ambiguous_zero_retention_is_refused_over_the_wire_too() {
        // `[store]`'s one break with the document's `0`-means-off rule, and it
        // has to hold on both paths: read as "off" it keeps everything, read
        // literally it keeps nothing, and the two are opposite.
        let err = patch("{}", r#"{"store":{"retain":"0"}}"#)
            .expect_err("a zero window should be refused");

        assert!(err.to_string().contains("forever"), "got: {err}");
    }

    // ---- the relay section -------------------------------------------------

    #[test]
    fn the_relay_reads_both_of_its_keys() {
        let after = applied("{}", r#"{"intent_relay":{"poll_ms":75,"max_attempts":7}}"#);

        assert_eq!(after.intent_relay.poll, Duration::from_millis(75));
        assert_eq!(after.intent_relay.max_attempts, 7);
    }

    #[test]
    fn the_relays_two_floors_hold_on_both_paths() {
        // A zero poll is "as fast as possible" rather than *never*, because a
        // zero period panics the ticker; a zero retry budget is one try, because
        // the outbox reads it that way and a document reporting `0` beside an
        // outbox doing `1` would be a config that lies.
        let after = applied("{}", r#"{"intent_relay":{"poll_ms":0,"max_attempts":0}}"#);
        assert_eq!(after.intent_relay.poll, Duration::from_millis(1));
        assert_eq!(after.intent_relay.max_attempts, 1);

        // ...and the file resolves the same way, which is what makes them one
        // rule rather than two that agree today.
        let from_file = resolve("", "intent_relay:\n  max_attempts: 0\n");
        assert_eq!(from_file.intent_relay.max_attempts, 1);
    }

    // ---- what cannot change while the process runs -------------------------

    #[test]
    fn naming_a_fixed_setting_at_its_current_value_is_not_a_change() {
        // The rule that makes the whole document a valid patch, and the one a
        // GitOps deployment depends on: sending back what was read is a no-op
        // rather than a refusal.
        let text = "http:\n  host: 0.0.0.0\n  port: 9999\n\
                    inventory:\n  config_path: pool.toml\n  runtime_config_path: state.toml\n";
        let before = resolve("/etc/sismatic", text);

        let after = applied(
            text,
            r#"{"http":{"host":"0.0.0.0","port":9999},
                "inventory":{"config_path":"/etc/sismatic/pool.toml",
                             "runtime_config_path":"/etc/sismatic/state.toml"}}"#,
        );

        assert_eq!(after, before);
    }

    #[test]
    fn moving_the_listen_socket_is_refused_and_says_why() {
        let err = patch(
            "http:\n  port: 8080\n",
            r#"{"http":{"host":"127.0.0.1","port":9090}}"#,
        )
        .expect_err("the port should not be movable");

        assert!(
            matches!(err, PatchError::Fixed(ref msg)
                if msg.contains("8080") && msg.contains("9090") && msg.contains("restart")),
            "the refusal should name both values and the remedy, got: {err}"
        );
    }

    #[test]
    fn a_unix_socket_is_anchored_to_the_config_file_and_empty_means_none() {
        let cfg = resolve("/etc/sismatic", "http:\n  socket: run/sismatic.sock\n");
        assert_eq!(
            cfg.http.socket,
            Some(PathBuf::from("/etc/sismatic/run/sismatic.sock"))
        );
        let cfg = resolve("/etc/sismatic", "http:\n  socket: /run/sismatic.sock\n");
        assert_eq!(cfg.http.socket, Some(PathBuf::from("/run/sismatic.sock")));
        let cfg = resolve("/etc/sismatic", "http:\n  socket: ''\n");
        assert_eq!(cfg.http.socket, None);
        // A socket is added beside TCP, never instead of it.
        assert_eq!(cfg.http.port, DEFAULT_PORT);
    }

    #[test]
    fn the_unix_socket_is_fixed_but_sending_it_back_is_no_change() {
        let text = "http:\n  socket: /run/sismatic.sock\n";
        let before = resolve("/etc/sismatic", text);
        let after = applied(
            text,
            r#"{"http":{"host":"127.0.0.1","port":8080,"socket":"/run/sismatic.sock"}}"#,
        );
        assert_eq!(after, before);

        let err = patch(text, r#"{"http":{"host":"127.0.0.1","port":8080}}"#)
            .expect_err("dropping the socket needs a restart");
        assert!(
            matches!(err, PatchError::Fixed(ref msg)
                if msg.contains("/run/sismatic.sock") && msg.contains("restart")),
            "got: {err}"
        );
    }

    #[test]
    fn repointing_the_devices_file_is_refused() {
        let err = patch("{}", r#"{"inventory":{"config_path":"/srv/other.toml"}}"#)
            .expect_err("the devices file should not be repointable");

        assert!(
            matches!(err, PatchError::Fixed(ref msg) if msg.contains("/srv/other.toml")),
            "got: {err}"
        );
    }

    #[test]
    fn a_refused_patch_applies_none_of_itself() {
        // Atomicity, stated on the one thing that can observe it: `patched` is
        // pure, so the proof is that the good half of a bad patch never reaches
        // a returned config at all.
        let err = patch(
            "{}",
            r#"{"sync":{"interval_secs":60},"store":{"retain":"5 fortnights"}}"#,
        )
        .expect_err("a bad value should refuse the whole patch");

        assert!(matches!(err, PatchError::Malformed(_)), "got: {err}");
    }

    // ---- the document ------------------------------------------------------

    #[test]
    fn a_document_states_every_setting_in_the_files_vocabulary() {
        let cfg = resolve(
            "/etc/sismatic",
            "sync:\n  interval_secs: 30\n  fields:\n    - name: RUNNING_STATE\n      interval_secs: 5\n    - name: FIRMWARE\n      interval_secs: 0\nstore:\n  retain: 1d\n  cleanup_interval: 5min\n  max_memory: 256MiB\n",
        );

        let doc = document(&cfg);

        assert_eq!(doc.sync.interval_secs, 30);
        assert_eq!(
            doc.sync.fields,
            vec![
                FieldSettings {
                    name: "RUNNING_STATE".to_owned(),
                    interval_secs: Some(5),
                },
                // Never is `0` and never is *stated*: an absent interval would
                // mean "inherit" on the way back in, which is the opposite.
                FieldSettings {
                    name: "FIRMWARE".to_owned(),
                    interval_secs: Some(0),
                },
            ]
        );
        assert_eq!(doc.store.retain, "1day");
        assert_eq!(doc.store.cleanup_interval, "5m");
        assert_eq!(doc.store.max_memory, "256MiB");
        assert_eq!(doc.intent_relay.poll_ms, 250);
        assert_eq!(doc.inventory.config_path, "/etc/sismatic/inventory.toml");
    }

    #[test]
    fn a_disabled_bound_is_reported_as_the_word_that_disables_it() {
        let cfg = resolve(
            "",
            "store:\n  retain: forever\n  cleanup_interval: never\n  max_memory: unlimited\n",
        );

        let doc = document(&cfg);

        assert_eq!(doc.store.retain, "forever");
        assert_eq!(doc.store.cleanup_interval, "never");
        assert_eq!(doc.store.max_memory, "unlimited");
    }

    #[test]
    fn a_fixed_retention_floor_is_reported_as_an_instant_the_parser_accepts() {
        // Not `Retention`'s `Display`, which writes `since <instant>` — prose for
        // a log, and text this parser refuses. The wire needs the form that goes
        // back in.
        let cfg = resolve("", "store:\n  retain: 2026-01-01\n");

        assert_eq!(document(&cfg).store.retain, "2026-01-01T00:00:00.000Z");
    }

    // ---- reading the source again ------------------------------------------

    #[test]
    fn a_source_folds_the_command_line_back_in_on_every_load() {
        // The reason `ConfigSource` keeps the overrides: a deployment started
        // with `--port 9999` must not see the file's port as a change every time
        // it reloads, which would refuse the reload forever.
        let source = ConfigSource {
            path: PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/server_configuration.yaml"
            )),
            overrides: Overrides {
                port: Some(9999),
                ..Overrides::default()
            },
        };

        let cfg = source.load().expect("the shipped config loads");

        assert_eq!(cfg.http.port, 9999);
        // ...and a reload of the same file is therefore a no-op, which is what
        // `dynamic::LiveSettings::reload` performs.
        let reloaded = source.load().expect("the shipped config loads again");
        assert_eq!(
            patched(&cfg, &document(&reloaded).as_patch()).expect("the reload should apply"),
            cfg
        );
    }
}

#[cfg(test)]
mod shipped_config_check {
    /// The config file that ships in this crate must be one the loader accepts.
    /// `deny_unknown_fields` makes that a real question: a section present in
    /// the YAML and absent from `RawServerConfig` is a startup failure, not a
    /// setting that is quietly ignored.
    #[test]
    fn the_shipped_configuration_parses() {
        let cfg = super::get_configuration(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/server_configuration.yaml"
        ))
        .expect("the shipped server_configuration.yaml must load");
        assert_eq!(
            cfg.intent_relay,
            super::IntentRelayConfig {
                poll: std::time::Duration::from_millis(250),
                max_attempts: 3,
            }
        );
        // The `[store]` section is the one whose values are prose, so "does the
        // shipped file load" and "does it load as what it reads like" are
        // genuinely different questions — a suffix this crate does not accept
        // would parse as a *different* window rather than as nothing.
        assert_eq!(
            cfg.store,
            super::StoreConfig {
                retain: super::Retention::Age(std::time::Duration::from_secs(24 * 60 * 60)),
                cleanup: Some(std::time::Duration::from_secs(5 * 60)),
                max_memory: Some(256 * 1024 * 1024),
                cleanup_on_remove: false,
            }
        );
    }

    /// The same question for the config baked into the container image, which
    /// `flake.nix` copies to /etc/sismatic/configuration.yaml rather than
    /// generating — precisely so this test can reach it. A key renamed out from
    /// under that file would otherwise be found by an operator watching a pod
    /// crash-loop, which is a slow and expensive place to learn it.
    #[test]
    fn the_container_configuration_parses() {
        let cfg = super::get_configuration(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/container_configuration.yaml"
        ))
        .expect("the shipped container_configuration.yaml must load");

        // The one setting the image exists to change. 127.0.0.1 here would
        // build an image whose port is bound inside its own netns and
        // reachable from nowhere — a fault no probe catches, because the
        // process is healthy and simply cannot be reached.
        assert_eq!(cfg.http.host, "0.0.0.0");
        assert_eq!(cfg.http.port, 8080);

        // Relative, and therefore anchored to the config file's own directory
        // — /etc/sismatic in the image. An absolute path here would still work
        // in the image and would silently stop working for anyone running the
        // same file outside one.
        assert_eq!(
            cfg.inventory.config_path,
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("inventory.yaml")
        );

        // Unset, and load-bearing: see the note in the file. A pod that
        // persisted its fleet to the container filesystem would lose it on the
        // next reschedule while still shadowing the devices file it was
        // mounted with.
        assert_eq!(cfg.inventory.runtime_config_path, None);

        // Everything the file does not state falls through to the built-in
        // defaults rather than to a copy of them. This pins that: the
        // assertions below are the constants at the top of this module, so a
        // deliberate change to one updates this test, and an image that
        // quietly froze an old value fails it.
        assert_eq!(
            cfg.store,
            super::StoreConfig {
                retain: super::Retention::Age(std::time::Duration::from_secs(
                    super::DEFAULT_RETAIN_SECS
                )),
                cleanup: Some(std::time::Duration::from_secs(
                    super::DEFAULT_CLEANUP_INTERVAL_SECS
                )),
                max_memory: Some(super::DEFAULT_MAX_MEMORY_BYTES),
                cleanup_on_remove: false,
            }
        );
        assert_eq!(
            cfg.intent_relay,
            super::IntentRelayConfig {
                poll: std::time::Duration::from_millis(super::DEFAULT_INTENT_RELAY_POLL_MS),
                max_attempts: super::DEFAULT_MAX_ATTEMPTS,
            }
        );
    }

    /// The fleet the image ships with has to be one core can read. An empty
    /// YAML document would not be — YAML reads it as null, and `RawConfig` is a
    /// mapping — so "ships an empty fleet" and "ships a file that loads" are
    /// two claims, and this is the second.
    #[test]
    fn the_container_device_set_parses() {
        let devices = sismatic_core::devices::config::load_raw(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/container_inventory.yaml"
        ))
        .expect("the shipped container_inventory.yaml must load");

        assert!(devices.devices.is_empty(), "the image ships an empty fleet");
        assert!(devices.groups.is_empty());
    }
}
