//! `sisctl direct …`: drive recorders without the server, by running the
//! separate `sisctl-direct` program with the rest of the command line.
//!
//! The same move as `git foo` running `git-foo`. `sisctl` has no dependency on
//! `sisctl-direct`, so it still cannot reach a recorder except through the
//! server's HTTP API, which is what the workspace's dependency check asserts of
//! a `client`. It only knows the other program's name.
//!
//! The program is looked up beside the running `sisctl` first, then on `PATH`.
//! Beside first, so a release tarball unpacked anywhere works without touching
//! `PATH`, and so a `sisctl` always runs the `sisctl-direct` it shipped with.
//!
//! `sisctl mcp` does not offer this. Its tools come from the HTTP operation
//! table, which has no entry for it, so a model driving `sisctl mcp` cannot
//! reach a recorder past the server.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The program `sisctl direct` runs.
pub const PROGRAM: &str = "sisctl-direct";

/// The arguments after `direct`, if `direct` is the subcommand of `argv`
/// (which starts with the program name).
///
/// Decided before clap parses anything, because clap applies `sisctl`'s global
/// options inside every subcommand: `sisctl direct -o json` would lose its
/// `-o json` to `sisctl`. Here everything after `direct` passes through
/// untouched. `sisctl`'s own options may come before it, and are skipped by
/// the shapes `command` declares for them, so this list never drifts from the
/// real one.
pub fn split(command: &clap::Command, argv: &[OsString]) -> Option<Vec<OsString>> {
    let globals: Vec<&clap::Arg> = command
        .get_arguments()
        .filter(|a| a.is_global_set())
        .collect();
    let takes_value = |arg: &clap::Arg| arg.get_action().takes_values();
    let mut rest = argv.iter().skip(1);
    while let Some(token) = rest.next() {
        let text = token.to_str()?;
        if let Some(long) = text.strip_prefix("--") {
            let (name, inline) = long
                .split_once('=')
                .map_or((long, false), |(n, _)| (n, true));
            let arg = globals.iter().find(|a| a.get_long() == Some(name))?;
            if takes_value(arg) && !inline {
                rest.next()?;
            }
        } else if let Some(short) = text.strip_prefix('-').filter(|s| !s.is_empty()) {
            let mut chars = short.chars();
            let flag = chars.next()?;
            let arg = globals.iter().find(|a| a.get_short() == Some(flag))?;
            if takes_value(arg) && chars.as_str().is_empty() {
                rest.next()?;
            }
        } else {
            return (text == "direct").then(|| rest.cloned().collect());
        }
    }
    None
}

/// The file name of [`PROGRAM`] on this platform (`sisctl-direct.exe` on
/// Windows).
fn file_name() -> String {
    format!("{PROGRAM}{}", std::env::consts::EXE_SUFFIX)
}

/// The first `sisctl-direct` beside `own_exe`, else on `path` (a `PATH`
/// value), that is a runnable file.
pub fn locate(own_exe: Option<&Path>, path: Option<&OsStr>) -> Option<PathBuf> {
    let beside = own_exe.and_then(Path::parent).map(Path::to_path_buf);
    let on_path = path.into_iter().flat_map(std::env::split_paths);
    beside
        .into_iter()
        .chain(on_path)
        .map(|dir| dir.join(file_name()))
        .find(|candidate| runnable(candidate))
}

#[cfg(unix)]
fn runnable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn runnable(path: &Path) -> bool {
    path.is_file()
}

/// Run `sisctl-direct` with `args`. On Unix this process becomes it, so the
/// terminal, signals and exit status are its own; elsewhere it is waited for
/// and its exit status passed on. Exit 1 if it cannot be found or started.
pub fn run(args: Vec<OsString>) -> ExitCode {
    let own = std::env::current_exe().ok();
    let path = std::env::var_os("PATH");
    let Some(program) = locate(own.as_deref(), path.as_deref()) else {
        eprintln!(
            "sisctl: {PROGRAM} is not installed. It drives recorders directly, without \
             sismatic-server, and ships beside sisctl in the sismatic release tarball and \
             in `nix run .#sisctl`; put it next to sisctl or on PATH."
        );
        return ExitCode::from(1);
    };
    let mut command = std::process::Command::new(&program);
    command.args(args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Only returns on failure.
        let err = command.exec();
        eprintln!("sisctl: cannot run {}: {err}", program.display());
        ExitCode::from(1)
    }
    #[cfg(not(unix))]
    match command.status() {
        Ok(status) => ExitCode::from(status.code().map_or(1, |c| c.clamp(0, 255) as u8)),
        Err(err) => {
            eprintln!("sisctl: cannot run {}: {err}", program.display());
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sisctl-direct-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn install(dir: &Path) -> PathBuf {
        let path = dir.join(file_name());
        std::fs::write(&path, "#!/bin/sh\n").expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        path
    }

    #[test]
    fn beside_sisctl_wins_over_path() {
        let beside = scratch("beside");
        let on_path = scratch("path");
        let own = beside.join("sisctl");
        let expected = install(&beside);
        install(&on_path);
        let path = std::env::join_paths([&on_path]).unwrap();
        assert_eq!(locate(Some(&own), Some(&path)), Some(expected));
    }

    #[test]
    fn path_is_searched_in_order_when_nothing_is_beside() {
        let own = scratch("own").join("sisctl");
        let empty = scratch("empty");
        let second = scratch("second");
        let expected = install(&second);
        let path = std::env::join_paths([&empty, &second]).unwrap();
        assert_eq!(locate(Some(&own), Some(&path)), Some(expected));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_run_is_skipped() {
        let dir = scratch("noexec");
        std::fs::write(dir.join(file_name()), "").expect("write");
        let path = std::env::join_paths([&dir]).unwrap();
        assert_eq!(locate(None, Some(&path)), None);
    }

    fn argv(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    fn command() -> clap::Command {
        clap::Command::new("sisctl")
            .arg(clap::Arg::new("host").long("host").global(true))
            .arg(
                clap::Arg::new("output")
                    .short('o')
                    .long("output")
                    .global(true),
            )
            .arg(
                clap::Arg::new("quiet")
                    .short('q')
                    .long("quiet")
                    .global(true)
                    .action(clap::ArgAction::SetTrue),
            )
            .subcommand(clap::Command::new("direct"))
            .subcommand(clap::Command::new("health"))
    }

    #[test]
    fn everything_after_direct_passes_through_untouched() {
        let got = split(
            &command(),
            &argv(&[
                "sisctl", "direct", "--host", "x", "-o", "json", "-q", "--help",
            ]),
        );
        assert_eq!(
            got,
            Some(argv(&["--host", "x", "-o", "json", "-q", "--help"]))
        );
    }

    #[test]
    fn sisctl_options_before_direct_are_skipped() {
        let got = split(
            &command(),
            &argv(&[
                "sisctl",
                "-q",
                "--host",
                "h",
                "-ojson",
                "--output=yaml",
                "direct",
                "ids",
            ]),
        );
        assert_eq!(got, Some(argv(&["ids"])));
    }

    #[test]
    fn other_commands_and_option_values_are_not_direct() {
        assert_eq!(split(&command(), &argv(&["sisctl", "health"])), None);
        // `direct` as an option's value is not the subcommand.
        assert_eq!(
            split(&command(), &argv(&["sisctl", "--host", "direct", "health"])),
            None
        );
        // An option sisctl does not know is left for clap to report.
        assert_eq!(
            split(&command(), &argv(&["sisctl", "--nope", "direct"])),
            None
        );
        assert_eq!(split(&command(), &argv(&["sisctl"])), None);
    }

    #[test]
    fn nothing_found_is_none() {
        assert_eq!(locate(None, None), None);
    }
}
