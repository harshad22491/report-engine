//! `mssql://user:password@SERVER\INSTANCE:1433/Database?trust=yes` in its parts.
use crate::{Error, Result};
use std::collections::BTreeMap;

/// Where a database is and how to sign in. A form fills this directly; [`crate::open`] reads it from text.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Address {
    /// `mssql`, `postgres`, `mysql`, `odbc`, `tally`.
    pub scheme: String,
    pub user: String,
    pub password: String,
    pub host: String,
    /// SQL Server's named instance: `SERVER\SQLEXPRESS`.
    pub instance: Option<String>,
    pub port: Option<u16>,
    pub database: String,
    /// `trust=yes`: accept the server's own certificate. `encrypt=yes|login|no`.
    /// `auth=windows`: sign in as the Windows user (SQL Server, on Windows).
    pub options: BTreeMap<String, String>,
}
/// The password never shows, not even in a debug print.
impl std::fmt::Debug for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}://{}/{}", self.scheme, self.place(), self.database)
    }
}
impl Address {
    pub fn parse(s: &str) -> Result<Address> {
        // a wrong address may hold a password: never repeat it
        let bad = |w: &str| Error::Open(format!("the address is not complete: {w}"));
        let (scheme, rest) = s.split_once("://").ok_or_else(|| bad("no ://"))?;
        let scheme = match scheme.to_ascii_lowercase().as_str() {
            "mssql" | "sqlserver" => "mssql",
            "postgres" | "postgresql" => "postgres",
            "mysql" | "mariadb" => "mysql",
            "tally" => "tally",
            _ => return Err(bad("unknown kind of database")),
        };
        let (rest, query) = match rest.rfind('?') {
            // a ? inside the password is before the last @
            Some(i) if !rest[i..].contains('@') => (&rest[..i], &rest[i + 1..]),
            _ => (rest, ""),
        };
        let (sign, place) = match rest.rfind('@') {
            Some(i) => (&rest[..i], &rest[i + 1..]),
            None => ("", rest),
        };
        let (user, password) = sign.split_once(':').unwrap_or((sign, ""));
        let (host, database) = place.split_once('/').unwrap_or((place, ""));
        let (host, port) = match host.rsplit_once([':', ',']) {
            Some((h, p)) if !h.contains(':') || h.ends_with(']') => (
                h,
                Some(p.parse().map_err(|_| bad("the port is not a number"))?),
            ),
            _ => (host, None),
        };
        let host = host.trim_matches(['[', ']']);
        let (host, instance) = match host.split_once('\\') {
            Some((h, i)) => (h, Some(i.to_string())),
            None => (host, None),
        };
        if host.is_empty() {
            return Err(bad("no server"));
        }
        let mut options = BTreeMap::new();
        for kv in query.split('&').filter(|x| !x.is_empty()) {
            let (k, v) = kv.split_once('=').unwrap_or((kv, "yes"));
            options.insert(k.to_ascii_lowercase(), percent(v));
        }
        Ok(Address {
            scheme: scheme.into(),
            user: percent(user),
            password: percent(password),
            host: percent(host),
            instance,
            port,
            database: percent(database),
            options,
        })
    }
    pub(crate) fn on(&self, key: &str) -> bool {
        self.options
            .get(key)
            .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "yes" | "true" | "1" | "on"))
    }
    pub(crate) fn option(&self, key: &str) -> Option<&str> {
        self.options.get(key).map(|s| s.as_str())
    }
    pub(crate) fn place(&self) -> String {
        let mut s = self.host.clone();
        if let Some(i) = &self.instance {
            s = format!("{s}\\{i}");
        }
        if let Some(p) = self.port {
            s = format!("{s}:{p}");
        }
        s
    }
}
/// `encrypt=no` in its spellings.
pub(crate) fn off(v: &str) -> bool {
    matches!(v, "no" | "off" | "false")
}
/// `%40` -> `@`; a % that is not followed by two hex digits stays.
fn percent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |x: Option<&u8>| x.and_then(|c| (*c as char).to_digit(16));
        match (b[i], hex(b.get(i + 1)), hex(b.get(i + 2))) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parts() {
        let a = Address::parse(r"mssql://sa:p@ss/w%3Frd@SRV\EXPRESS/Shop?trust=yes");
        // a / in the password must be written %2F; everything after the first / is the database
        assert!(a.is_ok());
        let a = Address::parse(r"sqlserver://sa:p@s%2Fs?w@SRV\EXPRESS/Shop?trust=yes").unwrap();
        assert_eq!((a.user.as_str(), a.password.as_str()), ("sa", "p@s/s?w"));
        assert_eq!(
            (a.host.as_str(), a.instance.as_deref()),
            ("SRV", Some("EXPRESS"))
        );
        assert_eq!(a.database, "Shop");
        assert!(a.on("trust"));
        let a = Address::parse("postgres://u:x@[::1]:5433/d").unwrap();
        assert_eq!((a.host.as_str(), a.port), ("::1", Some(5433)));
        assert_eq!(format!("{a:?}"), "postgres://::1:5433/d");
        assert!(Address::parse("mysql:///x").is_err());
    }
}
