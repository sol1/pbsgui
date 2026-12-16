//! Parsing of a PBS repository string.
//!
//! A repository is written as `[[auth-id@]host[:port]:]datastore[/namespace]`,
//! for example:
//!   - `backups`
//!   - `pbs.example.com:backups`
//!   - `pbs.example.com:8007:backups`
//!   - `svc@pbs!token@pbs.example.com:backups`
//!   - `root@pam@[2001:db8::1]:8007:backups`
//!   - `svc@pbs!token@pbs.example.com:8007:backups/team/project`
//!
//! The auth id may itself contain `@` (it is `user@realm`, optionally with a
//! `!tokenname` API token suffix), so the host is separated at the last `@`.
//! The host part of the string never contains `@`.
//!
//! A PBS datastore name cannot contain `/`, so a `/` in the datastore field
//! separates the datastore from an optional namespace path (which itself may be
//! nested, e.g. `team/project`). The namespace is sent to PBS as a separate `ns`
//! parameter, never folded into the datastore name.

use std::fmt;
use std::str::FromStr;

use crate::error::PbsError;

/// Default PBS API / backup protocol port.
pub const DEFAULT_PORT: u16 = 8007;

pub(crate) fn authority(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// A parsed PBS repository reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    /// Auth id (`user@realm`, optionally `user@realm!token`). `None` when not given.
    pub auth_id: Option<String>,
    /// Server host or IP. `None` means a local datastore (rare for this tool).
    pub host: Option<String>,
    /// TCP port. `None` means the [`DEFAULT_PORT`].
    pub port: Option<u16>,
    /// Datastore name (required), never including a namespace.
    pub datastore: String,
    /// Optional namespace path within the datastore (e.g. `team/project`).
    pub namespace: Option<String>,
}

impl Repository {
    /// The effective port, falling back to [`DEFAULT_PORT`].
    pub fn port(&self) -> u16 {
        self.port.unwrap_or(DEFAULT_PORT)
    }
}

impl FromStr for Repository {
    type Err = PbsError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        if s.is_empty() {
            return Err(PbsError::InvalidRepository("empty string".into()));
        }

        // Split the auth id (which may contain '@') from the host part at the
        // last '@'. The host part never contains '@'.
        let (auth_id, rest) = match s.rsplit_once('@') {
            Some((auth, rest)) => (Some(auth.to_string()), rest),
            None => (None, s),
        };

        let (host, port, store_and_ns) = parse_host_part(rest)?;

        // A datastore name cannot contain '/', so split an optional namespace
        // path off the datastore field.
        let (datastore, namespace) = match store_and_ns.split_once('/') {
            Some((ds, ns)) if !ns.is_empty() => (ds.to_string(), Some(ns.to_string())),
            _ => (store_and_ns, None),
        };

        if datastore.is_empty() {
            return Err(PbsError::InvalidRepository(format!(
                "missing datastore in {s:?}"
            )));
        }

        Ok(Repository {
            auth_id,
            host,
            port,
            datastore,
            namespace,
        })
    }
}

/// Parse `host[:port]:datastore`, `host:datastore`, or `datastore`, with
/// optional bracketed IPv6 host (`[2001:db8::1]:port:datastore`).
fn parse_host_part(rest: &str) -> Result<(Option<String>, Option<u16>, String), PbsError> {
    if let Some(after_bracket) = rest.strip_prefix('[') {
        // Bracketed IPv6 host.
        let close = after_bracket
            .find(']')
            .ok_or_else(|| PbsError::InvalidRepository(format!("unclosed '[' in {rest:?}")))?;
        let host = &after_bracket[..close];
        let tail = after_bracket[close + 1..]
            .strip_prefix(':')
            .ok_or_else(|| {
                PbsError::InvalidRepository(format!("expected ':' after ']' in {rest:?}"))
            })?;
        let (port, datastore) = split_port_datastore(tail, rest)?;
        return Ok((Some(host.to_string()), port, datastore));
    }

    let parts: Vec<&str> = rest.split(':').collect();
    match parts.as_slice() {
        [datastore] => Ok((None, None, (*datastore).to_string())),
        [host, datastore] => Ok((Some((*host).to_string()), None, (*datastore).to_string())),
        [host, port, datastore] => {
            let port = parse_port(port, rest)?;
            Ok((
                Some((*host).to_string()),
                Some(port),
                (*datastore).to_string(),
            ))
        }
        _ => Err(PbsError::InvalidRepository(format!(
            "too many ':' separated fields in {rest:?}"
        ))),
    }
}

/// Parse the tail after an IPv6 host: either `port:datastore` or `datastore`.
fn split_port_datastore(tail: &str, ctx: &str) -> Result<(Option<u16>, String), PbsError> {
    match tail.split_once(':') {
        Some((port, datastore)) => Ok((Some(parse_port(port, ctx)?), datastore.to_string())),
        None => Ok((None, tail.to_string())),
    }
}

fn parse_port(s: &str, ctx: &str) -> Result<u16, PbsError> {
    s.parse::<u16>()
        .map_err(|_| PbsError::InvalidRepository(format!("invalid port {s:?} in {ctx:?}")))
}

impl fmt::Display for Repository {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(auth) = &self.auth_id {
            write!(f, "{auth}@")?;
        }
        if let Some(host) = &self.host {
            if host.contains(':') && !host.starts_with('[') {
                write!(f, "[{host}]")?;
            } else {
                write!(f, "{host}")?;
            }
            if let Some(port) = self.port {
                write!(f, ":{port}")?;
            }
            write!(f, ":")?;
        }
        write!(f, "{}", self.datastore)?;
        if let Some(ns) = &self.namespace {
            write!(f, "/{ns}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Repository {
        s.parse().unwrap()
    }

    #[test]
    fn datastore_only() {
        let r = parse("backups");
        assert_eq!(r.auth_id, None);
        assert_eq!(r.host, None);
        assert_eq!(r.datastore, "backups");
        assert_eq!(r.port(), DEFAULT_PORT);
    }

    #[test]
    fn ipv6_display_and_http_authorities_remain_parseable() {
        let original = "u@pbs!token@[::1]:8007:store/team";
        assert_eq!(parse(original).to_string(), original);
        assert_eq!(parse(original).host.as_deref(), Some("::1"));
        assert_eq!(authority("::1", 8007), "[::1]:8007");
        assert_eq!(authority("pbs.example", 8007), "pbs.example:8007");
    }

    #[test]
    fn host_and_datastore() {
        let r = parse("pbs.example.com:backups");
        assert_eq!(r.host.as_deref(), Some("pbs.example.com"));
        assert_eq!(r.port, None);
        assert_eq!(r.datastore, "backups");
    }

    #[test]
    fn host_port_datastore() {
        let r = parse("pbs.example.com:8007:backups");
        assert_eq!(r.host.as_deref(), Some("pbs.example.com"));
        assert_eq!(r.port, Some(8007));
        assert_eq!(r.datastore, "backups");
    }

    #[test]
    fn auth_with_realm() {
        let r = parse("root@pam@pbs.example.com:backups");
        assert_eq!(r.auth_id.as_deref(), Some("root@pam"));
        assert_eq!(r.host.as_deref(), Some("pbs.example.com"));
        assert_eq!(r.datastore, "backups");
    }

    #[test]
    fn auth_token_port_datastore() {
        let r = parse("svc@pbs!tok@pbs.example.com:8007:backups");
        assert_eq!(r.auth_id.as_deref(), Some("svc@pbs!tok"));
        assert_eq!(r.host.as_deref(), Some("pbs.example.com"));
        assert_eq!(r.port, Some(8007));
        assert_eq!(r.datastore, "backups");
    }

    #[test]
    fn ipv6_host() {
        let r = parse("[2001:db8::1]:backups");
        assert_eq!(r.host.as_deref(), Some("2001:db8::1"));
        assert_eq!(r.port, None);
        assert_eq!(r.datastore, "backups");
    }

    #[test]
    fn ipv6_host_with_port_and_auth() {
        let r = parse("root@pam@[2001:db8::1]:8007:backups");
        assert_eq!(r.auth_id.as_deref(), Some("root@pam"));
        assert_eq!(r.host.as_deref(), Some("2001:db8::1"));
        assert_eq!(r.port, Some(8007));
        assert_eq!(r.datastore, "backups");
    }

    #[test]
    fn namespace_split_from_datastore() {
        let r = parse("svc@pbs!tok@pbs.example.com:8007:sanctum-backups/hq-testing");
        assert_eq!(r.datastore, "sanctum-backups");
        assert_eq!(r.namespace.as_deref(), Some("hq-testing"));
    }

    #[test]
    fn nested_namespace() {
        let r = parse("pbs.example.com:store/team/project");
        assert_eq!(r.datastore, "store");
        assert_eq!(r.namespace.as_deref(), Some("team/project"));
    }

    #[test]
    fn no_namespace_is_none() {
        assert_eq!(parse("pbs.example.com:backups").namespace, None);
        // A trailing slash with no namespace is treated as no namespace.
        assert_eq!(parse("pbs.example.com:backups/").namespace, None);
    }

    #[test]
    fn round_trips_via_display() {
        for s in [
            "backups",
            "pbs.example.com:backups",
            "pbs.example.com:8007:backups",
            "root@pam@pbs.example.com:8007:backups",
            "[2001:db8::1]:8007:backups",
            "svc@pbs!tok@pbs.example.com:8007:backups/team/project",
        ] {
            assert_eq!(parse(s).to_string(), s, "round trip failed for {s}");
        }
    }

    #[test]
    fn rejects_empty_and_bad_port() {
        assert!("".parse::<Repository>().is_err());
        assert!("host:notaport:ds".parse::<Repository>().is_err());
        assert!("a:b:c:d".parse::<Repository>().is_err());
    }
}
