//! `sisctl`: drive recorders through sismatic-server.
//!
//! The command line of the server, the way `docker` is the command line of
//! `dockerd`: every command is a request to the server's HTTP API, over TCP or
//! a Unix socket, and none of them can reach a recorder any other way. The
//! crate's kind (`client`) may depend on the client library and the wire
//! contract only, and the workspace's dependency check keeps it that way.
//! `sisctl direct` drives recorders without the server by running the separate
//! `sisctl-direct` program; see [`direct`].
//!
//! Layout: [`inputs`] declares every parameter once, for the command line and
//! for MCP; [`request`] turns parsed input into a request and runs it;
//! [`output`] prints the result and maps errors to exit codes; [`context`]
//! keeps named hosts; [`mcp`] serves the same operations as MCP tools.

mod context;
mod direct;
mod inputs;
mod mcp;
mod output;
mod request;

use std::io::{IsTerminal, Read as _, Write as _};
use std::process::ExitCode;

use clap::{CommandFactory, Parser, Subcommand};
use serde_json::Value;
use sismatic_client::{Client, ClientError, Options};

use crate::context::{Context, Contexts};
use crate::inputs::{
    ExportInput, FieldInput, FieldsInput, FileInput, FleetGroupsInput, FleetInput, HistoryInput,
    IdFileInput, IdInput, RecordInput, TargetInput, ValueInput, WaitInput,
};
use crate::output::{Format, exit_code, render};
use crate::request::{Follow, Recording, Request, duration, execute};

#[derive(Debug, Parser)]
#[command(
    name = "sisctl",
    version,
    about = "Drive Extron SIS recorders through sismatic-server",
    long_about = "Drive Extron SIS recorders through sismatic-server.\n\n\
        Every command is a request to the server's HTTP API, over TCP or a Unix socket. \
        Reads come from the server's store and say when they were taken; writes are \
        queued by the server, and sisctl waits for the device's answer unless -d is given.",
    after_help = "Host: --host, else SISMATIC_HOST, else --context / SISMATIC_CONTEXT, else the \
        current context, else http://127.0.0.1:8080.\n\
        Exit codes: 0 ok, 1 other, 2 usage, 3 not found, 4 refused by state, 5 device error, \
        6 write failed, 7 write canceled, 8 timed out waiting, 9 server unreachable."
)]
struct Cli {
    #[command(flatten)]
    globals: Globals,
    #[command(subcommand)]
    command: Command,
}

/// The options every command takes.
#[derive(Debug, clap::Args)]
struct Globals {
    /// The server: http://HOST:PORT, HOST:PORT, unix:///PATH or /PATH.
    #[arg(long, global = true, value_name = "HOST")]
    host: Option<String>,
    /// A context by name, instead of the current one.
    #[arg(long, global = true, value_name = "NAME")]
    context: Option<String>,
    /// Output format. Default: a table on a terminal, JSON otherwise.
    #[arg(short, long, global = true, value_enum)]
    output: Option<Format>,
    /// Print ids only, one per line.
    #[arg(short, long, global = true)]
    quiet: bool,
    /// Per-request timeout, e.g. 10s.
    #[arg(long, global = true, value_name = "DURATION", default_value = "10s")]
    request_timeout: String,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Check that sismatic-server is up.
    Health,
    /// Show the client and server versions.
    Version,
    /// List what the server can read and write, and what sisctl offers.
    #[command(subcommand)]
    Catalog(CatalogCmd),
    /// The latest reads across the fleet.
    #[command(subcommand)]
    Fleet(FleetCmd),
    /// Reads of one device or group, from the server's store.
    #[command(subcommand)]
    Read(ReadCmd),
    /// Start, stop and pause recordings.
    #[command(subcommand)]
    Record(RecordCmd),
    /// Write metadata fields (title, presenter, …).
    #[command(subcommand)]
    Meta(SetCmd),
    /// Write device settings.
    #[command(subcommand)]
    Setting(SetCmd),
    /// Reboot a device or every member of a group.
    Reboot {
        #[command(flatten)]
        input: RecordInput,
        /// Do not ask for confirmation.
        #[arg(long)]
        yes: bool,
    },
    /// Follow writes that were submitted.
    #[command(subcommand)]
    Write(WriteCmd),
    /// The devices the server manages.
    #[command(subcommand)]
    Device(DeviceCmd),
    /// Device groups.
    #[command(subcommand)]
    Group(GroupCmd),
    /// The inventory as a whole.
    #[command(subcommand)]
    Inventory(InventoryCmd),
    /// The server's own settings.
    #[command(subcommand)]
    Config(ConfigCmd),
    /// Named server addresses.
    #[command(subcommand)]
    Context(ContextCmd),
    /// Serve the operations as MCP tools over stdio, for an agent.
    Mcp {
        /// Expose reads only.
        #[arg(long, conflicts_with = "allow")]
        read_only: bool,
        /// Also expose these destructive classes: reboot, inventory, config.
        #[arg(long, value_delimiter = ',', value_name = "CLASS")]
        allow: Vec<String>,
    },
    /// Print a shell completion script.
    Completion { shell: clap_complete::Shell },
    /// Drive recorders directly over SSH, without the server (runs sisctl-direct).
    ///
    /// Everything after `direct` goes to the `sisctl-direct` program unchanged,
    /// so `sisctl direct --help` is its help. It is looked up beside sisctl,
    /// then on PATH. It bypasses the server's queue and its checks, so it
    /// suits a bench with no server, not a fleet.
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Direct {
        /// Arguments for sisctl-direct.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, num_args = 0..)]
        args: Vec<std::ffi::OsString>,
    },
}

#[derive(Debug, Subcommand)]
enum CatalogCmd {
    /// Fields the server can read.
    Reads,
    /// Commands, metadata fields and settings the server can write.
    Writes,
    /// The operations sisctl offers, with routes and safety class.
    Ops,
}

#[derive(Debug, Subcommand)]
enum FleetCmd {
    /// One row per device and field.
    Devices(FleetInput),
    /// One row per group and field, with whether the members agree.
    Groups(FleetGroupsInput),
}

#[derive(Debug, Subcommand)]
enum ReadCmd {
    /// The latest read of one field.
    Get(FieldInput),
    /// The latest read of every field.
    Ls(FieldsInput),
    /// The stored history of one field.
    History(HistoryInput),
}

#[derive(Debug, Subcommand)]
enum RecordCmd {
    /// Start recording.
    Start(RecordInput),
    /// Stop the recording.
    Stop(RecordInput),
    /// Pause the recording.
    Pause(RecordInput),
    /// The recording state the server has accepted.
    Status(TargetInput),
}

#[derive(Debug, Subcommand)]
enum SetCmd {
    /// Write one field.
    Set(ValueInput),
}

#[derive(Debug, Subcommand)]
enum WriteCmd {
    /// Show one write.
    Inspect(IdInput),
    /// Wait until writes settle.
    Wait(WaitInput),
    /// The writes submitted to a device or group.
    Ls(TargetInput),
}

#[derive(Debug, Subcommand)]
enum DeviceCmd {
    /// List devices.
    Ls,
    /// Show one device and its latest reads.
    Inspect(IdInput),
    /// Add a device from a YAML, TOML or JSON file.
    Add(FileInput),
    /// Replace a device's configuration from a file.
    Update(IdFileInput),
    /// Remove a device; its queued writes are canceled.
    Rm {
        #[command(flatten)]
        input: IdInput,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
enum GroupCmd {
    /// List groups.
    Ls,
    /// Show one group.
    Inspect(IdInput),
    /// Add a group from a file.
    Add(FileInput),
    /// Replace a group from a file.
    Update(IdFileInput),
    /// Remove a group; its members stay.
    Rm {
        #[command(flatten)]
        input: IdInput,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
enum InventoryCmd {
    /// Print the running inventory as a devices file.
    Export(ExportInput),
    /// Drop every runtime change and go back to the devices file.
    Reset {
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ConfigCmd {
    /// Show the settings the server runs under.
    Show,
    /// Change settings from a YAML, TOML or JSON patch file.
    Patch {
        #[command(flatten)]
        file: FileInput,
        #[arg(long)]
        yes: bool,
    },
    /// Read the server's config file again.
    Reload,
}

#[derive(Debug, Subcommand)]
enum ContextCmd {
    /// List contexts; the current one is marked.
    Ls,
    /// Add or replace a context.
    Create {
        name: String,
        /// The server: http://HOST:PORT or unix:///PATH.
        #[arg(long = "server", value_name = "HOST")]
        server: String,
        #[arg(long)]
        description: Option<String>,
        /// Make it the current context.
        #[arg(long = "use")]
        make_current: bool,
    },
    /// Make a context current.
    Use { name: String },
    /// Remove a context.
    Rm { name: String },
    /// Show the host a command would use now, and why.
    Show,
}

/// Read a body file: by extension, else JSON then YAML.
fn read_body(input: &FileInput) -> Result<Value, ClientError> {
    let path = &input.file;
    let invalid =
        |e: &dyn std::fmt::Display| ClientError::Invalid(format!("{}: {e}", path.display()));
    let text = if path.as_os_str() == "-" {
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| invalid(&e))?;
        s
    } else {
        std::fs::read_to_string(path).map_err(|e| invalid(&e))?
    };
    match path.extension().and_then(|e| e.to_str()) {
        Some("toml") => toml::from_str::<Value>(&text).map_err(|e| invalid(&e)),
        Some("json") => serde_json::from_str(&text).map_err(|e| invalid(&e)),
        _ => serde_json::from_str(&text)
            .or_else(|_| serde_saphyr::from_str::<Value>(&text))
            .map_err(|e| invalid(&e)),
    }
}

/// Ask before a destructive request, unless `--yes` was given.
fn confirm(request: &Request, yes: bool) -> Result<(), ClientError> {
    if yes {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        return Err(ClientError::Invalid(format!(
            "refusing to {} without --yes",
            request.describe()
        )));
    }
    eprint!("{}? [y/N] ", request.describe());
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin()
        .read_line(&mut answer)
        .map_err(|e| ClientError::Invalid(e.to_string()))?;
    if matches!(answer.trim(), "y" | "Y" | "yes") {
        Ok(())
    } else {
        Err(ClientError::Invalid("not confirmed".to_owned()))
    }
}

/// Turn a command into a request, asking first where it is destructive.
fn request_of(command: Command) -> Result<Request, ClientError> {
    let follow = |i: &RecordInput| Follow::from_opts(&i.write);
    let request = match command {
        Command::Health => Request::Health,
        Command::Version => Request::Version,
        Command::Catalog(CatalogCmd::Reads) => Request::CatalogReads,
        Command::Catalog(CatalogCmd::Writes) => Request::CatalogWrites,
        Command::Catalog(CatalogCmd::Ops) => Request::CatalogOps,
        Command::Fleet(FleetCmd::Devices(i)) => Request::FleetDevices((&i).into()),
        Command::Fleet(FleetCmd::Groups(i)) => Request::FleetGroups((&i).into()),
        Command::Read(ReadCmd::Get(i)) => {
            Request::ReadField(i.target.clone(), i.field.clone(), (&i).into())
        }
        Command::Read(ReadCmd::Ls(i)) => Request::ReadFields(i.target.clone(), (&i).into()),
        Command::Read(ReadCmd::History(i)) => {
            Request::ReadHistory(i.target.clone(), i.field.clone(), (&i).into())
        }
        Command::Record(RecordCmd::Start(i)) => {
            Request::Record(Recording::Start, i.target.clone(), follow(&i)?)
        }
        Command::Record(RecordCmd::Stop(i)) => {
            Request::Record(Recording::Stop, i.target.clone(), follow(&i)?)
        }
        Command::Record(RecordCmd::Pause(i)) => {
            Request::Record(Recording::Pause, i.target.clone(), follow(&i)?)
        }
        Command::Record(RecordCmd::Status(i)) => Request::RecordStatus(i.target),
        Command::Meta(SetCmd::Set(i)) => {
            let how = Follow::from_opts(&i.write)?;
            Request::SetMeta(i.target, i.field, i.value, how)
        }
        Command::Setting(SetCmd::Set(i)) => {
            let how = Follow::from_opts(&i.write)?;
            Request::SetSetting(i.target, i.field, i.value, how)
        }
        Command::Reboot { input, yes } => {
            let r = Request::Reboot(input.target.clone(), follow(&input)?);
            confirm(&r, yes)?;
            r
        }
        Command::Write(WriteCmd::Inspect(i)) => Request::WriteInspect(i.id),
        Command::Write(WriteCmd::Wait(i)) => {
            Request::WriteWait(i.ids, duration(i.timeout.as_deref())?)
        }
        Command::Write(WriteCmd::Ls(i)) => Request::WriteHistory(i.target),
        Command::Device(DeviceCmd::Ls) => Request::DeviceList,
        Command::Device(DeviceCmd::Inspect(i)) => Request::DeviceInspect(i.id),
        Command::Device(DeviceCmd::Add(f)) => Request::DeviceAdd(read_body(&f)?),
        Command::Device(DeviceCmd::Update(i)) => Request::DeviceUpdate(i.id, read_body(&i.file)?),
        Command::Device(DeviceCmd::Rm { input, yes }) => {
            let r = Request::DeviceRm(input.id);
            confirm(&r, yes)?;
            r
        }
        Command::Group(GroupCmd::Ls) => Request::GroupList,
        Command::Group(GroupCmd::Inspect(i)) => Request::GroupInspect(i.id),
        Command::Group(GroupCmd::Add(f)) => Request::GroupAdd(read_body(&f)?),
        Command::Group(GroupCmd::Update(i)) => Request::GroupUpdate(i.id, read_body(&i.file)?),
        Command::Group(GroupCmd::Rm { input, yes }) => {
            let r = Request::GroupRm(input.id);
            confirm(&r, yes)?;
            r
        }
        Command::Inventory(InventoryCmd::Export(i)) => Request::InventoryExport((&i).into()),
        Command::Inventory(InventoryCmd::Reset { yes }) => {
            let r = Request::InventoryReset;
            confirm(&r, yes)?;
            r
        }
        Command::Config(ConfigCmd::Show) => Request::ConfigShow,
        Command::Config(ConfigCmd::Patch { file, yes }) => {
            let r = Request::ConfigPatch(read_body(&file)?);
            confirm(&r, yes)?;
            r
        }
        Command::Config(ConfigCmd::Reload) => Request::ConfigReload,
        Command::Context(_)
        | Command::Mcp { .. }
        | Command::Completion { .. }
        | Command::Direct { .. } => {
            unreachable!("handled before a request is built")
        }
    };
    Ok(request)
}

fn context_command(cmd: ContextCmd, cli: &Globals) -> Result<String, ClientError> {
    let mut file = Contexts::load()?;
    Ok(match cmd {
        ContextCmd::Ls => {
            let mut out = String::new();
            for (name, ctx) in &file.contexts {
                let mark = if file.current.as_deref() == Some(name) {
                    "*"
                } else {
                    " "
                };
                out.push_str(&format!(
                    "{mark} {name}  {}{}\n",
                    ctx.host,
                    ctx.description
                        .as_deref()
                        .map(|d| format!("  ({d})"))
                        .unwrap_or_default()
                ));
            }
            if out.is_empty() {
                out = format!(
                    "no contexts; the default host is {}\n",
                    sismatic_client::DEFAULT_HOST
                );
            }
            out
        }
        ContextCmd::Create {
            name,
            server,
            description,
            make_current,
        } => {
            sismatic_client::Host::parse(&server)
                .map_err(|e| ClientError::Invalid(e.to_string()))?;
            file.contexts.insert(
                name.clone(),
                Context {
                    host: server,
                    description,
                },
            );
            if make_current {
                file.current = Some(name.clone());
            }
            let path = file.save()?;
            format!("saved context {name} in {}\n", path.display())
        }
        ContextCmd::Use { name } => {
            if !file.contexts.contains_key(&name) {
                return Err(ClientError::Invalid(format!("no context named `{name}`")));
            }
            file.current = Some(name.clone());
            file.save()?;
            format!("current context: {name}\n")
        }
        ContextCmd::Rm { name } => {
            if file.contexts.remove(&name).is_none() {
                return Err(ClientError::Invalid(format!("no context named `{name}`")));
            }
            if file.current.as_deref() == Some(&name) {
                file.current = None;
            }
            file.save()?;
            format!("removed context {name}\n")
        }
        ContextCmd::Show => {
            let host = context::resolve(cli.host.as_deref(), cli.context.as_deref())?;
            format!("{host}\n")
        }
    })
}

fn client(cli: &Globals) -> Result<Client, ClientError> {
    let host = context::resolve(cli.host.as_deref(), cli.context.as_deref())?;
    let timeout = humantime::parse_duration(&cli.request_timeout)
        .map_err(|e| ClientError::Invalid(format!("--request-timeout: {e}")))?;
    Client::with_options(
        host,
        Options {
            timeout,
            user_agent: format!("sisctl/{}", env!("CARGO_PKG_VERSION")),
            ..Options::default()
        },
    )
}

fn fail(err: &ClientError) -> ExitCode {
    eprintln!("sisctl: {err}");
    ExitCode::from(exit_code(err))
}

#[tokio::main]
async fn main() -> ExitCode {
    // Before clap, so `sisctl direct …` hands its arguments over untouched;
    // see `direct::split`. The `Direct` variant below is what puts it in
    // `--help` and in completions.
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if let Some(args) = direct::split(&Cli::command(), &argv) {
        return direct::run(args);
    }
    let Cli {
        globals: cli,
        command,
    } = Cli::parse();
    let format = cli.output.unwrap_or(if std::io::stdout().is_terminal() {
        Format::Table
    } else {
        Format::Json
    });

    let command = match command {
        Command::Direct { args } => return direct::run(args),
        Command::Completion { shell } => {
            clap_complete::generate(shell, &mut Cli::command(), "sisctl", &mut std::io::stdout());
            return ExitCode::SUCCESS;
        }
        Command::Context(cmd) => {
            return match context_command(cmd, &cli) {
                Ok(text) => {
                    print!("{text}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(&e),
            };
        }
        Command::Mcp { read_only, allow } => {
            let known = mcp::allow_classes();
            if let Some(bad) = allow.iter().find(|a| !known.contains(a.as_str())) {
                return fail(&ClientError::Invalid(format!(
                    "--allow {bad}: not a class; use {}",
                    known.into_iter().collect::<Vec<_>>().join(", ")
                )));
            }
            let client = match client(&cli) {
                Ok(c) => c,
                Err(e) => return fail(&e),
            };
            let server = mcp::Mcp::new(
                client,
                mcp::Exposure {
                    read_only,
                    allow: allow.into_iter().collect(),
                },
            );
            return match server.serve_stdio().await {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("sisctl mcp: {e}");
                    ExitCode::FAILURE
                }
            };
        }
        other => other,
    };

    let client = match client(&cli) {
        Ok(c) => c,
        Err(e) => return fail(&e),
    };
    let request = match request_of(command) {
        Ok(r) => r,
        Err(e) => return fail(&e),
    };
    match execute(&client, request.clone()).await {
        Ok(out) => {
            print!("{}", render(&request, &out, format, cli.quiet));
            ExitCode::SUCCESS
        }
        Err(e) => {
            // A failed or timed-out write still says which writes it was, on
            // stdout, so a script can follow them up.
            if !e.records().is_empty() && !cli.quiet {
                let out = serde_json::json!({ "writes": e.records() });
                let shown = render(
                    &request,
                    &request::Output {
                        value: out,
                        ids: Vec::new(),
                        raw: None,
                    },
                    format,
                    false,
                );
                print!("{shown}");
            }
            fail(&e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(words: &[&str]) -> Vec<std::ffi::OsString> {
        words.iter().map(std::ffi::OsString::from).collect()
    }

    /// The pre-parse against sisctl's real options, so a new global option
    /// with a value cannot make `sisctl --that VALUE direct` misread.
    #[test]
    fn direct_is_found_after_sisctls_own_options() {
        let command = Cli::command();
        let got = direct::split(
            &command,
            &argv(&[
                "sisctl",
                "--host",
                "h",
                "--context",
                "c",
                "-o",
                "json",
                "-q",
                "--request-timeout",
                "5s",
                "direct",
                "-c",
                "inv.yaml",
                "ids",
            ]),
        );
        assert_eq!(got, Some(argv(&["-c", "inv.yaml", "ids"])));
        assert_eq!(direct::split(&command, &argv(&["sisctl", "health"])), None);
    }

    /// The `Direct` variant exists for `--help` and completions; the real
    /// work happens before clap. Parsing it still succeeds, so the two agree.
    #[test]
    fn clap_accepts_direct_with_any_arguments() {
        let cli = Cli::try_parse_from(argv(&["sisctl", "direct", "--help", "-x"])).expect("parse");
        assert!(matches!(cli.command, Command::Direct { .. }));
    }
}
