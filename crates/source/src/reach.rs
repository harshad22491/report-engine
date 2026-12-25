//! Reaching a server: every attempt ends in time, and says something a person can act on.
use crate::{Address, Error, Result};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc;
use std::time::Duration;

/// Seconds a server has for the first answer. Clients have their own clocks for parts of it, but name lookups,
/// certificate checks and a few reads have none, so the whole attempt runs beside us and is left behind.
pub(crate) const PATIENCE: u64 = 20;
const LOOK: u64 = 5;

/// `f` on a thread of its own, for so many seconds. A thread that hangs is left alone; it ends when its
/// connection does. `None`: too late.
pub(crate) fn within<T: Send + 'static>(
    seconds: u64,
    f: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (tell, hear) = mpsc::channel();
    let started = std::thread::Builder::new()
        .name("reaching a server".into())
        .spawn(move || {
            let _ = tell.send(f());
        });
    started.ok()?;
    hear.recv_timeout(Duration::from_secs(seconds)).ok()
}

/// Run one attempt to connect.
pub(crate) fn attempt<T: Send + 'static>(
    a: &Address,
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    attempt_for(PATIENCE + 5, a, f)
}
fn attempt_for<T: Send + 'static>(
    seconds: u64,
    a: &Address,
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    match within(seconds, f) {
        #[cfg(feature = "odbc")]
        Some(Err(Error::Open(m))) if m == crate::odbc::NO_DRIVER => Err(Error::Open(m)),
        Some(Err(Error::Open(m))) => Err(Error::Open(why(a, &m))),
        Some(Err(Error::Timeout(m))) => Err(Error::Open(why(a, &m))),
        Some(r) => r,
        None => Err(Error::Open(why(a, ""))),
    }
}
fn usual(a: &Address) -> Option<u16> {
    a.port.or(match a.scheme.as_str() {
        "postgres" => Some(5432),
        "mysql" => Some(3306),
        // a named instance has a port of its own, which only the server knows
        "mssql" if a.instance.is_none() => Some(1433),
        _ => None,
    })
}
/// What stands in the way: the name, the network, the port or the conversation. `m`: what the client said.
fn why(a: &Address, m: &str) -> String {
    let m = plain(m);
    let host = a.host.clone();
    let Some(port) = usual(a) else {
        let i = a.instance.clone().unwrap_or_default();
        return format!(
            "the instance {i} on {host} was not found. Its port is told by the service \"SQL Server Browser\" \
             on the server; ask the IT person for the port number and write that instead of the instance{m}"
        );
    };
    let looked = within(LOOK, move || {
        (host.as_str(), port)
            .to_socket_addrs()
            .map(|x| x.collect::<Vec<_>>())
    });
    let host = &a.host;
    let all = match looked {
        Some(Ok(all)) if !all.is_empty() => all,
        _ => {
            return format!(
                "no server called {host} is known in this network. Check the spelling, or write its number, \
                 such as 192.168.1.10; from outside the office the VPN must be on"
            )
        }
    };
    let mut refused = false;
    for one in all.iter().take(2) {
        match TcpStream::connect_timeout(one, Duration::from_secs(LOOK)) {
            Ok(_) => {
                return format!(
                    "{host} answers on port {port}, but not as this kind of database does. \
                     Check that this is the port of the database; if it is, something between here and the \
                     server holds the data back, such as a firewall, a virus scanner or the VPN{m}"
                )
            }
            Err(e) => refused |= e.kind() == std::io::ErrorKind::ConnectionRefused,
        }
    }
    if refused {
        let more = match a.scheme.as_str() {
            "mssql" => ", the database is not running, or TCP/IP is switched off in the SQL Server Configuration Manager",
            _ => ", or the database is not running",
        };
        return format!(
            "the computer {host} is there, but nothing answers on port {port}. The port is another one{more}"
        );
    }
    format!(
        "{host} does not answer on port {port}. The computer is off, the address is another one, or a firewall \
         is in the way; from outside the office the VPN must be on"
    )
}
/// The client's own words, when they say something: ` (…)`.
fn plain(m: &str) -> String {
    let mut m = m.trim().trim_end_matches('.').to_string();
    // `CodecError { IO error: `OS Error 10060 (FormatMessageW() returned error 317) (os error 10060)' }`
    let codes = [
        "os error 10060",
        "os error 110",
        "os error 11",
        "os error 35",
    ];
    let low = m.to_lowercase();
    if m.is_empty() || codes.iter().any(|c| low.contains(c)) || low.contains("timed out") {
        return String::new();
    }
    if m.chars().count() > 200 {
        m = m.chars().take(200).collect::<String>() + "...";
    }
    format!(" ({m})")
}

pub(crate) const OPEN: &str =
    "This connection is not encrypted: whoever can listen in on the network between here and \
    the server can read the rows that travel";
pub(crate) const OLD: &str = "This connection uses old encryption (TLS 1.0 or 1.1), the only kind the server knows. It can \
    be broken by whoever can listen in on the network; ask IT to install the updates that bring TLS 1.2";
/// What to tell about a connection by the encryption the server names; empty: none.
pub(crate) fn notice(version: &str) -> Option<String> {
    let v = version
        .trim()
        .to_uppercase()
        .replace(' ', "")
        .replace("TLSV", "")
        .replace("TLS", "");
    match v.as_str() {
        "" => Some(format!("{OPEN}.")),
        "1" | "1.0" | "1.1" | "SSLV3" => Some(format!("{OLD}.")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(port: u16) -> Address {
        Address::parse(&format!("mssql://a:b@127.0.0.1:{port}/x")).unwrap()
    }
    #[test]
    fn a_server_that_never_answers() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let a = at(l.local_addr().unwrap().port());
        let t = std::time::Instant::now();
        let r = attempt_for(1, &a, || {
            std::thread::sleep(Duration::from_secs(60));
            Ok(())
        });
        assert!(t.elapsed().as_secs() < 5);
        let m = r.unwrap_err().to_string();
        assert!(
            m.contains("answers on port") && m.contains("firewall"),
            "{m}"
        );
    }
    #[test]
    fn nothing_there() {
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let a = at(port);
        let raw = "CodecError { IO error: `OS Error 10060 (os error 10060)' }";
        let m = attempt_for(1, &a, move || Err::<(), _>(Error::Open(raw.into())));
        let m = m.unwrap_err().to_string();
        assert!(
            m.contains("nothing answers on port") && !m.contains("Codec"),
            "{m}"
        );
        // what is no question of reaching it stays as it is
        let r = attempt_for(1, &a, || Err::<(), _>(Error::Login("no".into())));
        assert_eq!(r, Err(Error::Login("no".into())));
        let a = Address::parse("mysql://a:b@no-such-host.invalid/x").unwrap();
        let m = attempt_for(1, &a, || Err::<(), _>(Error::Open("x".into())));
        assert!(m.unwrap_err().to_string().contains("no server called"));
    }
    #[test]
    fn what_is_said_about_encryption() {
        assert!(notice("").unwrap().contains("not encrypted"));
        for old in ["TLSv1", "TLSv1.0", "TLS 1.1"] {
            assert!(notice(old).unwrap().contains("old encryption"), "{old}");
        }
        assert_eq!(notice("TLSv1.2").or(notice("TLSv1.3")), None);
    }
}
