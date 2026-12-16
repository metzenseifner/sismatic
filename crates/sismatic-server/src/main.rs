//! The composition root: read the two config files, then hand the resolved
//! values to [`sismatic_server::run`], which starts both sides of the system on
//! one Tokio runtime — the `sync` write-side task set ([`sismatic_sync::spawn`])
//! and the read-side http-api ([`sismatic_http_api::run`]).
//!
//! Every impure step lives here: the server config read, the environment read
//! that helps locate it, and the device config read that `inventory.config_path`
//! names. Each is one line — the point being that the logic they feed is pure
//! and unit-tested, [`resolve_config_path`] included.
//!
//! Which file to read is itself a three-layer fallback, most specific first:
//!
//! 1. `--config`, for a one-off run or a systemd unit that names its own file,
//! 2. `SISMATIC_SERVER__CONFIG`, for an environment that pins one
//!    deployment-wide,
//! 3. `configuration.yaml`, so neither has to be named at all.
//!
//! That mirrors the precedence the file's *contents* resolve by (see
//! [`sismatic_server::configuration`]): the more specific layer wins, and every
//! layer is optional.
//!
//! `SISMATIC_SERVER__CONFIG` is spelled like every other variable — the prefix,
//! then a key path — but it is the one this binary reads by hand, because it is
//! the one that cannot be a config key: it names *which* document to load, and
//! so must be answered before there is a document to look in. It comes from
//! [`CONFIG_PATH_ENV`] rather than a literal here, because the loader has to
//! exclude precisely the variable this reads, and two spellings of one name
//! would eventually disagree.
//!
//! Because every layer is optional, the file can be missing entirely — and that
//! one failure is answered by the help text rather than by a panic, since help
//! is what lists the three layers. See [`exit_with_help`].
//!
//! Every other flag sits *above* a config that has already been fully resolved
//! — file and environment both — so they are folded in here rather than in the
//! resolver, in one step, by mapping [`Args`] into an [`Overrides`] and applying
//! it once; see [`ServerConfig::with_overrides`]. Every flag is therefore an
//! `Option` with no clap-side default: a default supplied by clap would be
//! indistinguishable from one the operator typed, and would outrank everything
//! below it on every run.
//!
//! [`Args`] and [`Overrides`] are near-identical products, and that repetition
//! is the price of the boundary rather than an oversight: [`Args`] is `clap`'s
//! shape — attributes, short flags, help text — and [`Overrides`] is the
//! library's, with no dependency on how the values were collected. Mapping one
//! to the other is the single place a flag is tied to the setting it names.
//!
//! The same reasoning keeps clap's `env` attribute off these flags. The
//! environment already reaches these two settings as
//! `SISMATIC_SERVER__HTTP__HOST` and `SISMATIC_SERVER__HTTP__PORT`, read
//! alongside every other key by the loader; a clap-side `env` would give one
//! variable two readers that must agree, and would still leave every key
//! *without* a flag — `sync.interval_secs`, `store.retain` — needing the
//! other mechanism anyway. One mechanism, one derivation rule. So the full
//! precedence for a host or a port is:
//!
//! 1. `--host` / `--port`,
//! 2. `SISMATIC_SERVER__HTTP__HOST` / `SISMATIC_SERVER__HTTP__PORT`,
//! 3. `http:` in the file,
//! 4. the built-in constant.
//!
//! `--inventory-config-path` layers the same way over
//! `SISMATIC_SERVER__INVENTORY__CONFIG_PATH` and `inventory.config_path:`, with
//! one difference worth knowing: a relative path from the file or the
//! environment is anchored to the config file's directory, and one typed on the
//! command line is not. See
//! [the module docs](sismatic_server::configuration#relative-paths).
//!
//! `--device-host` and `--device-port-base` are the exception to all of the
//! above: they have no config key and no environment variable, and they do not
//! go through [`Overrides`]. They move where the server *dials* each device —
//! the same rule, from the same code, as `simulated-fleet --host` and
//! `--port-base` use to decide where each unit *listens* — so that a production
//! devices file can be run against a simulated fleet on one machine:
//!
//! ```text
//! simulated-fleet inventory.yaml --host 127.0.0.1 --port-base 2301
//! sismatic-server --device-host 127.0.0.1 --device-port-base 2301
//! ```
//!
//! A testing aid, not a deployment setting, which is why neither the file nor
//! the environment can reach it. See [`sismatic_core::devices::placement`].
//!
//! `inventory.runtime_config_path` has no flag. It names a file the server
//! *writes*, and a command-line path would be anchored differently from the one
//! in the document it is overriding — an ambiguity worth taking on for a file
//! that is read, and not for one that is produced.
//!
//! [`CONFIG_PATH_ENV`]: sismatic_server::configuration::CONFIG_PATH_ENV
//! [`ServerConfig::with_overrides`]: sismatic_server::configuration::ServerConfig::with_overrides
//! [`Overrides`]: sismatic_server::configuration::Overrides

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use sismatic_server::telemetry::{get_subscriber, init_subscriber};

use clap::{CommandFactory, Parser};
use sismatic_core::devices::config;
use sismatic_core::devices::config::RawConfig;
use sismatic_core::devices::placement::Placement;
use sismatic_http_api::ApiDoc;
use sismatic_server::configuration::{
    CONFIG_PATH_ENV, ConfigSource, INVENTORY_CONFIG_PATH_KEY, INVENTORY_RUNTIME_CONFIG_PATH_KEY,
    InventoryOrigins, Origin, Overrides, ServerConfig, env_var,
};
use sismatic_server::run;
use sismatic_server::schema::EnvSchema;
use tracing::{info, instrument, warn};

#[derive(Parser, Debug)]
#[command(version, author="Jonathan L. Komar", about, long_about = None)]
struct Args {
    /// Path to server configuration file e.g. configuration.yaml
    /// [env: SISMATIC_SERVER__CONFIG] [default: configuration.yaml]
    #[arg(short, long)]
    config_path: Option<PathBuf>,

    /// Path to devices configuration file
    /// [env: SISMATIC_SERVER__INVENTORY__CONFIG_PATH] [default: from config]
    #[arg(short, long)]
    inventory_config_path: Option<PathBuf>,

    /// Host to serve on e.g. 127.0.0.1
    /// [env: SISMATIC_SERVER__HTTP__HOST] [default: from config, else 127.0.0.1]
    #[arg(short = 'H', long)]
    host: Option<String>,

    /// Port to serve on e.g. 8080
    /// [env: SISMATIC_SERVER__HTTP__PORT] [default: from config, else 8080]
    #[arg(short, long)]
    port: Option<u16>,

    /// Also serve on this Unix socket, e.g. /run/sismatic/sismatic.sock. The
    /// TCP host:port stays bound, for clients on other machines
    /// [env: SISMATIC_SERVER__HTTP__SOCKET] [default: from config, else none]
    #[arg(long, value_name = "PATH")]
    socket: Option<PathBuf>,

    /// Dial every device on this address instead of the one the devices file
    /// gives it, e.g. 127.0.0.1. The device-side twin of `simulated-fleet
    /// --host`; the API and any persisted state keep the file's address
    #[arg(long, value_name = "ADDR")]
    device_host: Option<String>,

    /// Dial devices on consecutive ports from here, in devices-file order,
    /// instead of their own. The twin of `simulated-fleet --port-base`; a
    /// device added at runtime takes the next port after the file's
    // `1..` rather than `u16`: the simulator's `--port-base 0` means "kernel,
    // choose", which a client cannot follow — it would dial port 0.
    #[arg(long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
    device_port_base: Option<u16>,

    /// Print every environment variable this server accepts, as JSON, and exit
    // `exclusive` because this answers a question about the binary rather than
    // about a deployment: combining it with `--port` would suggest the output
    // depended on the flags, and it does not. A `//` comment, not a doc one —
    // clap prints doc comments as help, and this is a note to the next
    // maintainer rather than to an operator.
    #[arg(long, exclusive = true)]
    env_schema: bool,

    /// Print the OpenAPI document this server serves at /api-docs/openapi.json, and exit
    // Same reasoning as `--env-schema`: a fact about the binary, not a
    // deployment. It is how `flake.nix` reads the document without starting a
    // server in the build sandbox, which the http-ui schema check diffs the
    // committed `schema.d.ts` against.
    #[arg(long, exclusive = true)]
    openapi: bool,

    /// Print the fields this server reads and the names it writes, as served at
    /// /v1/reads and /v1/writes, as JSON, and exit
    // Same reasoning again. It is how the Python SDK's `Literal` field names are
    // generated from the binary they will talk to, rather than from the device
    // crate, which no client may depend on.
    #[arg(long, exclusive = true)]
    catalogs: bool,
}

/// Which server config file to read. Pure and total: the environment is read by
/// the caller and passed in, so the precedence rule is a function of its
/// arguments and testable without touching the process environment.
fn resolve_config_path(arg: Option<PathBuf>, env: Option<OsString>) -> (PathBuf, Origin) {
    // Think: flag, then environment variable, then `configuration.yaml`, the same precedence
    // as every other layer.
    /// Server config used when neither `--config` nor `SISMATIC_SERVER__CONFIG`
    /// names one.
    const DEFAULT_CONFIG_PATH: &str = "configuration.yaml";

    // The origin travels with the path so the startup log can say which layer
    // answered — the first thing to ask of a server reading the wrong file.
    arg.map(|path| (path, Origin::Flag))
        .or_else(|| env.map(|var| (PathBuf::from(var), Origin::Environment)))
        .unwrap_or_else(|| (PathBuf::from(DEFAULT_CONFIG_PATH), Origin::Default))
}

/// `path` as the process will open it, for a log reader who does not know the
/// working directory. Lexical only: never fails on a file that is not there.
fn absolute(path: &Path) -> String {
    std::path::absolute(path)
        .unwrap_or_else(|_| path.to_owned())
        .display()
        .to_string()
}

/// Report a usage problem the way clap reports a bad flag — the message, then
/// the full help, on stderr — and exit without starting anything.
///
/// Reserved for the one failure the help text actually answers: no config file
/// where we looked. Help lists `--config`, its environment variable and its
/// default, which is exactly the missing knowledge. Every *other* failure here
/// still panics, because help cannot tell an operator what is wrong with a file
/// that parsed badly.
fn exit_with_help(message: impl fmt::Display) -> ! {
    // Think: print to stderr and exit with 2, the usage code, so stdout stays clean for a
    // caller piping it.
    /// clap's exit code for a usage error, kept distinct from the `1` a server
    /// that started and then failed would produce.
    const USAGE: i32 = 2;

    // Both streams are stderr so that stdout stays clean for a caller piping
    // this binary, and so the message cannot interleave behind the help.
    eprintln!("error: {message}\n");
    eprint!("{}", Args::command().render_help());
    std::process::exit(USAGE)
}

#[tokio::main]
async fn main() -> Result<(), std::io::Error> {
    // Principle: answer before logging: `--env-schema` and `--openapi` return before the
    // subscriber is installed, since the subscriber writes to stdout.
    let args = Args::parse();

    // Before the subscriber, deliberately. `get_subscriber` formats bunyan onto
    // *stdout*, so a logger installed first would interleave startup lines with
    // the document and hand `jq` something that is not JSON. Nothing above this
    // point logs, so there is nothing to lose by answering here and leaving.
    if args.env_schema {
        print_env_schema();
        return Ok(());
    }
    if args.openapi {
        print_openapi();
        return Ok(());
    }
    if args.catalogs {
        print_catalogs();
        return Ok(());
    }

    let subscriber = get_subscriber("sismatic-server".into(), "info".into());
    init_subscriber(subscriber);

    // Read by hand rather than through the config layer, because it decides
    // which document that layer reads. The name comes from `configuration` so
    // the one variable answered here and the one dropped there cannot drift.
    let (config_path, config_origin) =
        resolve_config_path(args.config_path, std::env::var_os(CONFIG_PATH_ENV));

    // Asked before the read rather than recovered from it afterwards: the
    // `config` crate reports a missing file as a `Foreign` error wrapping an
    // `io::Error`, so telling it apart from a parse failure would mean
    // downcasting through the error type. Asking the filesystem states the
    // distinction that matters instead of inferring it.
    match config_path.try_exists() {
        Ok(true) => {}
        Ok(false) => exit_with_help(format_args!("no config file at {}", config_path.display())),
        Err(e) => exit_with_help(format_args!("cannot reach {}: {e}", config_path.display())),
    }

    info!(
        config_path = %config_path.display(),
        absolute_path = %absolute(&config_path),
        origin = %config_origin,
        named_by = match config_origin {
            Origin::Flag => "--config-path",
            Origin::Environment => CONFIG_PATH_ENV,
            _ => "built-in default",
        },
        "reading server config"
    );

    // Both layers above the document, bound together and kept: the file to read,
    // and the flags to fold in over it. Kept rather than consumed because
    // `POST /v1/config/reload` is this same load performed again, and a reload
    // that forgot the flags would resolve to something this process never
    // started with — see `configuration::ConfigSource`.
    //
    // The flags are the one layer neither the file nor the environment can
    // express. They are folded in by `load` rather than inside `resolve_config`,
    // so that resolver stays a function of the document alone, and in one call
    // rather than per section so there is one answer to where a flag takes
    // effect.
    let source = ConfigSource {
        path: config_path,
        overrides: Overrides {
            inventory_config_path: args.inventory_config_path,
            host: args.host,
            port: args.port,
            socket: args.socket,
        },
    };

    let cfg = source
        .load()
        .unwrap_or_else(|e| panic!("reading server config {}: {e}", source.path.display()));

    // Only for the log, so a failure to work it out is reported rather than fatal:
    // the load above has already read the same inputs successfully.
    let origins = source
        .inventory_origins()
        .inspect_err(|e| warn!(error = %e, "could not tell which layer named the inventory paths"))
        .ok();
    let devices = load_device_set(&cfg, origins);

    // Not part of `ConfigSource`: these place the *devices*, not the server, and
    // no file or environment layer names them — they exist to run a production
    // inventory against `simulated-fleet` on one machine. They are fixed for
    // the life of the process, so a reload or an inventory reset keeps them.
    let placement = Placement {
        host: args.device_host,
        port_base: args.device_port_base,
    };

    run(cfg, source, devices, placement, shutdown_signal()).await
}

/// Write the environment surface to stdout as JSON.
///
/// The machine-readable half of `--help`, and the input to everything in
/// `flake.nix` that has to name these variables: the documentation table, the
/// example `ConfigMap`, and the check that fails when either drifts. It is
/// JSON rather than a table because the flake renders several shapes from it
/// and a parser for a pretty table would be a second place to be wrong.
///
/// Derived, not written: see [`sismatic_server::schema`] for how the key set
/// comes off `RawServerConfig`'s own type, and why that removed a bug rather
/// than only a chore.
fn print_env_schema() {
    // Think: report a rendering failure as a usage error rather than a panic.
    let schema = EnvSchema::of_server_config();
    // Infallible in practice — the document is plain data — but a panic here
    // would be a strange way for `--env-schema` to fail, so it is reported like
    // any other usage problem.
    match serde_json::to_string_pretty(&schema) {
        Ok(json) => println!("{json}"),
        Err(e) => exit_with_help(format_args!("rendering the environment schema: {e}")),
    }
}

/// Write the OpenAPI document to stdout as JSON.
///
/// The same document `/api-docs/openapi.json` serves, from the same
/// [`ApiDoc::document`]; pretty-printed only so a diff of it reads.
fn print_openapi() {
    // Think: report a rendering failure as a usage error rather than a panic.
    match ApiDoc::document().to_pretty_json() {
        Ok(json) => println!("{json}"),
        Err(e) => exit_with_help(format_args!("rendering the OpenAPI document: {e}")),
    }
}

/// Write the two instruction catalogs to stdout as one JSON object,
/// `{"reads": <GET /v1/reads>, "writes": <GET /v1/writes>}`.
fn print_catalogs() {
    let (reads, writes) = sismatic_server::instruction_catalogs();
    match serde_json::to_string_pretty(&serde_json::json!({ "reads": reads, "writes": writes })) {
        Ok(json) => println!("{json}"),
        Err(e) => exit_with_help(format_args!("rendering the catalogs: {e}")),
    }
}

/// Wait for the operator's interrupt — the process's one shutdown trigger.
///
/// A named function rather than the inline `async` block it replaces, purely so
/// [`macro@instrument`] has an item to attach to. The span it opens covers the
/// *wait*, so it is entered at startup and closed when the wait ends, whichever
/// way it ends: either ctrl-c arrived, or `run`'s `select!` dropped this future
/// because the http server went down first. That is why the arrival is also an
/// event — the span's close says the wait is over, the event inside it says a
/// signal is what ended it.
///
/// No `skip`: there are no arguments to record, so the span carries the
/// function's location and nothing else.
#[instrument(name = "await_shutdown_signal")]
async fn shutdown_signal() {
    tokio::signal::ctrl_c().await.expect("ctrl-c handler");
    info!("ctrl-c received");
}

/// The device set this process starts with: the persisted state if there is
/// any, otherwise the devices file.
///
/// The document as written, not the resolved fleet — the server keeps it so a
/// device added at runtime inherits `[defaults]` exactly as one in the file
/// does, and resolution happens once inside `run`.
///
/// # The one thing worth being loud about
///
/// When `inventory.runtime_config_path` names a file that exists, it **wins**,
/// and the
/// devices file is not read at all. That is what makes a fleet edited through
/// the API survive a restart, and it is also the most confusing state this
/// server can be in: an operator edits the devices file, restarts, and nothing
/// changes.
///
/// So it is a `warn!` and not an `info!`, it names both paths, and it names the
/// route that undoes it. A log line is a poor substitute for the surprise not
/// happening — which is why the setting is unset by default, and why a
/// deployment that never turns it on can never reach this branch.
fn load_device_set(cfg: &ServerConfig, origins: Option<InventoryOrigins>) -> RawConfig {
    // Think: persisted runtime state wins over the devices file when it exists, and a `warn`
    // says so, naming the reset route that adopts the file again. Every other branch
    // is an `info` naming the file read, the layer that named it, and what was not used.
    let inventory = &cfg.inventory.config_path;
    let inventory_origin = origins.map(|o| o.config_path);
    let inventory_named_by = named_by(
        inventory_origin,
        Some("--inventory-config-path"),
        INVENTORY_CONFIG_PATH_KEY,
    );
    let runtime_origin = origins.map(|o| o.runtime_config_path);
    let runtime_named_by = named_by(runtime_origin, None, INVENTORY_RUNTIME_CONFIG_PATH_KEY);

    match &cfg.inventory.runtime_config_path {
        None => info!(
            origin = %display_origin(runtime_origin),
            "no runtime inventory state configured ({INVENTORY_RUNTIME_CONFIG_PATH_KEY} unset); \
             device changes made through the API are not persisted"
        ),
        Some(state) if state.exists() => {
            warn!(
                runtime_config_path = %state.display(),
                runtime_absolute_path = %absolute(state),
                runtime_origin = %display_origin(runtime_origin),
                runtime_named_by = %runtime_named_by,
                config_path = %inventory.display(),
                config_origin = %display_origin(inventory_origin),
                config_named_by = %inventory_named_by,
                used = true,
                "loading the device set from persisted runtime state; the devices file is \
                 NOT being read. POST /v1/inventory/reset adopts it again"
            );
            return config::load_raw(state).unwrap_or_else(|e| {
                panic!("loading persisted device state {}: {e}", state.display())
            });
        }
        Some(state) => info!(
            runtime_config_path = %state.display(),
            runtime_absolute_path = %absolute(state),
            origin = %display_origin(runtime_origin),
            named_by = %runtime_named_by,
            used = false,
            "runtime inventory state configured but not present yet; reading the devices \
             file, and the first API change to the device set will write this file"
        ),
    }

    info!(
        config_path = %inventory.display(),
        absolute_path = %absolute(inventory),
        origin = %display_origin(inventory_origin),
        named_by = %inventory_named_by,
        "reading the device set from the devices file"
    );
    config::load_raw(inventory)
        .unwrap_or_else(|e| panic!("loading devices config {}: {e}", inventory.display()))
}

/// An origin for a log field; `unknown` when it could not be worked out.
fn display_origin(origin: Option<Origin>) -> String {
    origin.map_or_else(|| "unknown".to_owned(), |o| o.to_string())
}

/// The exact thing an operator would change to move a path: the flag, the
/// variable, or the key in the config file — the log line's "named by".
fn named_by(origin: Option<Origin>, flag: Option<&str>, key: &str) -> String {
    match origin {
        Some(Origin::Flag) => flag.unwrap_or("flag").to_owned(),
        Some(Origin::Environment) => env_var(key),
        Some(Origin::File) => format!("{key} in the server config file"),
        Some(Origin::Default) => "built-in default".to_owned(),
        None => "unknown".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(arg: Option<&str>, env: Option<&str>) -> (PathBuf, Origin) {
        resolve_config_path(arg.map(PathBuf::from), env.map(OsString::from))
    }

    #[test]
    fn the_cli_argument_wins_over_every_layer_below_it() {
        assert_eq!(
            resolve(Some("/etc/one-off.yaml"), Some("/etc/deployment.yaml")),
            (PathBuf::from("/etc/one-off.yaml"), Origin::Flag)
        );
    }

    #[test]
    fn the_environment_answers_when_the_cli_names_nothing() {
        assert_eq!(
            resolve(None, Some("/etc/deployment.yaml")),
            (PathBuf::from("/etc/deployment.yaml"), Origin::Environment)
        );
    }

    #[test]
    fn the_built_in_default_answers_when_neither_layer_does() {
        assert_eq!(
            resolve(None, None),
            (PathBuf::from("configuration.yaml"), Origin::Default)
        );
    }
}
