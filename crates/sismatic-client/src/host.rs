//! Where the server is: a TCP base URL or a Unix socket.
//!
//! Spelled the way `DOCKER_HOST` is, so a deployment that knows one knows the
//! other:
//!
//! | text                               | means                                  |
//! |------------------------------------|----------------------------------------|
//! | `http://10.0.0.5:8080`             | TCP, as written                        |
//! | `10.0.0.5:8080`, `localhost:8080`  | TCP, `http://` assumed                 |
//! | `unix:///run/sismatic/sismatic.sock` | the Unix socket at that absolute path |
//! | `/run/sismatic/sismatic.sock`      | the same: a bare absolute path is a socket |
//!
//! `https://` is refused, because this build carries no TLS and the server
//! speaks none: a client that silently fell back to plain HTTP would be worse
//! than one that says so.

use std::fmt;
use std::path::PathBuf;

/// The default the server listens on, and so the client's default too.
pub const DEFAULT_HOST: &str = "http://127.0.0.1:8080";

/// A parsed server address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Host {
    /// A base URL with no path, e.g. `http://10.0.0.5:8080`.
    Tcp(String),
    /// The path of a Unix socket.
    Unix(PathBuf),
}

/// Why a host string was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostError(pub String);

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HostError {}

impl Host {
    /// Parse a host as the table in the module docs spells it.
    ///
    /// # Errors
    ///
    /// [`HostError`] for an empty string, an unsupported scheme, a relative
    /// socket path, or a URL that carries a path or query.
    pub fn parse(text: &str) -> Result<Self, HostError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(HostError("the server host is empty".to_owned()));
        }
        if let Some(path) = text.strip_prefix("unix://") {
            return Self::socket(path, text);
        }
        if text.starts_with('/') {
            return Self::socket(text, text);
        }
        if text.starts_with("https://") {
            return Err(HostError(format!(
                "{text}: https is not supported; sismatic-server speaks plain HTTP \
                 (use http:// on a trusted network, or a unix:// socket on the same machine)"
            )));
        }
        let url = if text.contains("://") {
            text.to_owned()
        } else {
            format!("http://{text}")
        };
        let parsed = reqwest::Url::parse(&url)
            .map_err(|e| HostError(format!("{text}: not a server address ({e})")))?;
        if parsed.scheme() != "http" {
            return Err(HostError(format!(
                "{text}: unsupported scheme `{}`; use http:// or unix://",
                parsed.scheme()
            )));
        }
        if parsed.host_str().is_none() {
            return Err(HostError(format!("{text}: names no host")));
        }
        if parsed.path() != "/" || parsed.query().is_some() || parsed.fragment().is_some() {
            return Err(HostError(format!(
                "{text}: a server address is a host and port only, with no path or query"
            )));
        }
        Ok(Self::Tcp(url.trim_end_matches('/').to_owned()))
    }

    fn socket(path: &str, text: &str) -> Result<Self, HostError> {
        if !path.starts_with('/') {
            return Err(HostError(format!(
                "{text}: a socket path must be absolute, as in unix:///run/sismatic/sismatic.sock"
            )));
        }
        if cfg!(not(unix)) {
            return Err(HostError(format!(
                "{text}: Unix sockets are not available on this platform"
            )));
        }
        Ok(Self::Unix(PathBuf::from(path)))
    }

    /// The URL requests are addressed to. A socket has no host of its own, so
    /// requests over one name `localhost`, which the server ignores.
    pub(crate) fn base_url(&self) -> &str {
        match self {
            Self::Tcp(url) => url,
            Self::Unix(_) => "http://localhost",
        }
    }
}

impl fmt::Display for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tcp(url) => f.write_str(url),
            Self::Unix(path) => write!(f, "unix://{}", path.display()),
        }
    }
}

impl std::str::FromStr for Host {
    type Err = HostError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tcp_spellings() {
        assert_eq!(
            Host::parse("http://10.0.0.5:8080").unwrap(),
            Host::Tcp("http://10.0.0.5:8080".into())
        );
        assert_eq!(
            Host::parse("10.0.0.5:8080").unwrap(),
            Host::Tcp("http://10.0.0.5:8080".into())
        );
        assert_eq!(
            Host::parse("http://localhost:8080/").unwrap(),
            Host::Tcp("http://localhost:8080".into())
        );
    }

    #[cfg(unix)]
    #[test]
    fn socket_spellings() {
        let want = Host::Unix(PathBuf::from("/run/sismatic/sismatic.sock"));
        assert_eq!(
            Host::parse("unix:///run/sismatic/sismatic.sock").unwrap(),
            want
        );
        assert_eq!(Host::parse("/run/sismatic/sismatic.sock").unwrap(), want);
        assert_eq!(want.to_string(), "unix:///run/sismatic/sismatic.sock");
    }

    #[test]
    fn refusals_say_what_to_do() {
        assert!(
            Host::parse("https://x:1")
                .unwrap_err()
                .0
                .contains("plain HTTP")
        );
        assert!(
            Host::parse("unix://run/s.sock")
                .unwrap_err()
                .0
                .contains("absolute")
        );
        assert!(
            Host::parse("http://x:1/v1")
                .unwrap_err()
                .0
                .contains("no path")
        );
        assert!(Host::parse("ftp://x").unwrap_err().0.contains("scheme"));
        assert!(Host::parse("  ").is_err());
    }
}
