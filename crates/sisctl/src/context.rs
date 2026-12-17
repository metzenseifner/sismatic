//! Named server addresses, as `docker context` keeps them.
//!
//! A context is a name for a host. One is current, and a command with no
//! `--host` uses it, so switching between a staging server and the production one
//! is `sisctl context use <name>` rather than a flag on every command.
//!
//! Which host a command talks to, first match wins:
//!
//! 1. `--host`
//! 2. `SISMATIC_HOST`
//! 3. `--context`, then `SISMATIC_CONTEXT`, naming a context
//! 4. the current context
//! 5. `http://127.0.0.1:8080`, the server's own default
//!
//! The file is TOML at `$SISCTL_CONFIG`, else
//! `$XDG_CONFIG_HOME/sisctl/config.toml`, else `~/.config/sisctl/config.toml`:
//!
//! ```toml
//! current = "staging"
//!
//! [contexts.staging]
//! host = "unix:///run/sismatic/sismatic.sock"
//!
//! [contexts.hall]
//! host = "http://10.0.150.5:8080"
//! description = "building A"
//! ```

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use sismatic_client::{ClientError, DEFAULT_HOST, Host};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contexts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    #[serde(default)]
    pub contexts: BTreeMap<String, Context>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Context {
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Where the contexts file lives.
#[must_use]
pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("SISCTL_CONFIG").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("sisctl").join("config.toml")
}

impl Contexts {
    /// The file's contents; an absent file is no contexts.
    ///
    /// # Errors
    ///
    /// [`ClientError::Invalid`] for a file that exists and cannot be read.
    pub fn load() -> Result<Self, ClientError> {
        let path = path();
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text)
                .map_err(|e| ClientError::Invalid(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(ClientError::Invalid(format!("{}: {e}", path.display()))),
        }
    }

    /// Write the file, creating its directory.
    ///
    /// # Errors
    ///
    /// [`ClientError::Invalid`] when the file cannot be written.
    pub fn save(&self) -> Result<PathBuf, ClientError> {
        let path = path();
        let fail =
            |e: &dyn std::fmt::Display| ClientError::Invalid(format!("{}: {e}", path.display()));
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| fail(&e))?;
        }
        let text = toml::to_string(self).map_err(|e| fail(&e))?;
        std::fs::write(&path, text).map_err(|e| fail(&e))?;
        Ok(path)
    }
}

/// Settle the host by the order in the module docs.
///
/// # Errors
///
/// [`ClientError::Invalid`] for an unparseable host or an unknown context.
pub fn resolve(flag_host: Option<&str>, flag_context: Option<&str>) -> Result<Host, ClientError> {
    let invalid = |e: sismatic_client::HostError| ClientError::Invalid(e.to_string());
    if let Some(host) = flag_host {
        return Host::parse(host).map_err(invalid);
    }
    if let Some(host) = std::env::var("SISMATIC_HOST")
        .ok()
        .filter(|h| !h.trim().is_empty())
    {
        return Host::parse(&host).map_err(invalid);
    }
    let named = flag_context.map(str::to_owned).or_else(|| {
        std::env::var("SISMATIC_CONTEXT")
            .ok()
            .filter(|c| !c.is_empty())
    });
    let file = Contexts::load()?;
    let name = named.or_else(|| file.current.clone());
    match name {
        Some(name) => match file.contexts.get(&name) {
            Some(ctx) => Host::parse(&ctx.host).map_err(invalid),
            None => Err(ClientError::Invalid(format!(
                "no context named `{name}`; `sisctl context ls` lists them"
            ))),
        },
        None => Host::parse(DEFAULT_HOST).map_err(invalid),
    }
}
