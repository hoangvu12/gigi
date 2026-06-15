//! The Riot Client lockfile — the local API entry point.
//!
//! `%LocalAppData%\Riot Games\Riot Client\Config\lockfile`, a single
//! colon-separated line: `name:pid:port:password:protocol`. It exists only while
//! the Riot Client is running.

use std::path::PathBuf;

/// Parsed lockfile contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lockfile {
    pub name: String,
    pub pid: u32,
    /// Local Riot Client API port.
    pub port: u16,
    /// Per-session password (HTTP Basic, username `riot`).
    pub password: String,
    /// Always `https` (self-signed cert → accept invalid certs).
    pub protocol: String,
}

/// Default lockfile path.
pub fn lockfile_path() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_default();
    PathBuf::from(base)
        .join("Riot Games")
        .join("Riot Client")
        .join("Config")
        .join("lockfile")
}

/// Parse the lockfile's single line.
pub fn parse(contents: &str) -> Option<Lockfile> {
    let line = contents.trim();
    let mut parts = line.split(':');
    let name = parts.next()?.to_string();
    let pid = parts.next()?.parse().ok()?;
    let port = parts.next()?.parse().ok()?;
    let password = parts.next()?.to_string();
    let protocol = parts.next()?.to_string();
    Some(Lockfile {
        name,
        pid,
        port,
        password,
        protocol,
    })
}

/// Read and parse the lockfile at `path`.
pub fn read(path: &std::path::Path) -> std::io::Result<Lockfile> {
    let contents = std::fs::read_to_string(path)?;
    parse(&contents).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "malformed lockfile")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_line() {
        let lf = parse("Riot Client:12345:52119:Hh3aXmSecret:https").unwrap();
        assert_eq!(lf.name, "Riot Client");
        assert_eq!(lf.pid, 12345);
        assert_eq!(lf.port, 52119);
        assert_eq!(lf.password, "Hh3aXmSecret");
        assert_eq!(lf.protocol, "https");
    }

    #[test]
    fn trims_trailing_newline() {
        let lf = parse("Riot Client:1:2:pw:https\n").unwrap();
        assert_eq!(lf.protocol, "https");
        assert_eq!(lf.password, "pw");
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse("not-a-lockfile").is_none());
        assert!(parse("a:b:c:d:e").is_none()); // pid/port not numeric
    }
}
