//! The running program. Tally takes questions and changes on the same port, so everything goes out through one
//! door, [`post`], which lets nothing through but a request to export one collection.
use super::xml::{escape, objects, said, spelled, Node};
use super::{day, is_object};
use crate::addr::Address;
use crate::{Error, Result};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// A company that is open in Tally.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Company {
    pub name: String,
    pub guid: String,
    pub number: String,
    pub books_from: Option<NaiveDate>,
    pub last_voucher: Option<NaiveDate>,
    /// Marks that rise with every voucher and every master that is entered, altered or deleted.
    pub vouchers: Option<i64>,
    pub masters: Option<i64>,
}
impl Company {
    /// The same set of books. A year that was split off has the GUID of the old company.
    pub(super) fn is(&self, o: &Company) -> bool {
        (&self.guid, &self.number, self.books_from) == (&o.guid, &o.number, o.books_from)
    }
}
/// Seconds for a list that Tally has at hand, and for one that it must go through its books for.
const SHORT: u64 = 20;
const LONG: u64 = 300;
const PORT: u16 = 9000;

/// The companies that are open in Tally now. Nothing else can be read.
pub fn companies(a: &Address) -> Result<Vec<Company>> {
    let q = question(
        "Companies",
        "Company",
        "NAME, GUID, COMPANYNUMBER, BOOKSFROM, LASTVOUCHERDATE, ALTVCHID, ALTMSTID",
        "",
        "",
    );
    let text = post(a, &q, SHORT)?;
    let mut out = vec![];
    objects(&text, |t| t == "COMPANY", &mut |n: Node| {
        let number = |t: &str| n.get(t).parse().ok();
        let name = match n.get("NAME") {
            "" => n.name.clone(),
            s => s.to_string(),
        };
        out.push(Company {
            name,
            guid: n.get("GUID").into(),
            number: n.get("COMPANYNUMBER").into(),
            books_from: day(n.get("BOOKSFROM")),
            last_voucher: day(n.get("LASTVOUCHERDATE")),
            vouchers: number("ALTVCHID"),
            masters: number("ALTMSTID"),
        });
        Ok(())
    })?;
    out.retain(|c| !c.name.is_empty());
    Ok(out)
}
/// The one that is meant: the one named in the address, or the only one that is open.
pub fn choose(a: &Address, open: &[Company]) -> Result<Company> {
    let same = |x: &str, y: &str| x.trim().to_lowercase() == y.trim().to_lowercase();
    let names = || {
        let n: Vec<String> = open.iter().map(|c| format!("“{}”", c.name)).collect();
        n.join(", ")
    };
    if open.is_empty() {
        return Err(Error::Open(format!(
            "Tally is running on {}, but no company is open in it. Open {} in Tally, then try again",
            place(a),
            match a.database.trim() {
                "" => "the company".into(),
                n => format!("“{n}”"),
            }
        )));
    }
    let hits: Vec<&Company> = match a.database.trim() {
        "" => open.iter().collect(),
        n => open.iter().filter(|c| same(&c.name, n)).collect(),
    };
    match hits[..] {
        [one] => Ok(one.clone()),
        [] => Err(Error::Open(format!(
            "“{}” is not open in Tally; {} {}. Open the right company in Tally, then try again",
            a.database.trim(),
            names(),
            if open.len() > 1 { "are" } else { "is" }
        ))),
        _ if a.database.trim().is_empty() => Err(Error::Open(format!(
            "several companies are open in Tally: {}. Say which one is meant",
            names()
        ))),
        _ => Err(Error::Open(format!(
            "two companies called “{}” are open in Tally. Close the one that is not meant",
            a.database.trim()
        ))),
    }
}
fn place(a: &Address) -> String {
    format!("{}:{}", a.host, a.port.unwrap_or(PORT))
}

/// One collection. `inside` are Tally's settings for it, `filter` which objects are wanted.
fn question(id: &str, kind: &str, fetch: &str, inside: &str, filter: &str) -> String {
    let (formula, by) = match filter.is_empty() {
        true => (String::new(), ""),
        false => (
            format!(
                "<SYSTEM TYPE=\"Formulae\" NAME=\"Wanted\">{}</SYSTEM>",
                escape(filter)
            ),
            "<FILTERS>Wanted</FILTERS>",
        ),
    };
    format!(
        "<ENVELOPE><HEADER><VERSION>1</VERSION><TALLYREQUEST>Export</TALLYREQUEST><TYPE>Collection</TYPE><ID>{id}</ID></HEADER>\
         <BODY><DESC><STATICVARIABLES><SVEXPORTFORMAT>$$SysName:XML</SVEXPORTFORMAT>{inside}</STATICVARIABLES><TDL><TDLMESSAGE>\
         {formula}<COLLECTION NAME=\"{id}\" ISMODIFY=\"No\"><TYPE>{kind}</TYPE><FETCH>{fetch}</FETCH>{by}</COLLECTION>\
         </TDLMESSAGE></TDL></DESC></BODY></ENVELOPE>"
    )
}
/// What is asked again and again of one company.
pub(super) struct Books<'a> {
    pub at: &'a Address,
    pub company: &'a Company,
    pub from: NaiveDate,
    pub to: NaiveDate,
}
impl Books<'_> {
    /// Objects of one kind with these fields; `over` and `upto` are AlterIDs, by which even one full day can be
    /// read in pieces. Returns how many bytes came.
    pub fn read(
        &self,
        kind: &str,
        fetch: &str,
        (over, upto): (Option<i64>, Option<i64>),
        each: &mut dyn FnMut(Node) -> Result<()>,
    ) -> Result<usize> {
        let inside = format!(
            "<SVCURRENTCOMPANY>{}</SVCURRENTCOMPANY><SVFROMDATE TYPE=\"Date\">{}</SVFROMDATE><SVTODATE TYPE=\"Date\">{}</SVTODATE>",
            escape(&self.company.name),
            self.from.format("%Y%m%d"),
            self.to.format("%Y%m%d")
        );
        let mut only: Vec<String> = vec![];
        only.extend(over.map(|n| format!("$AlterID > {n}")));
        only.extend(upto.map(|n| format!("$AlterID <= {n}")));
        if kind == "Voucher" && self.company.books_from.is_none_or(|b| b < self.from) {
            only.push(format!(
                "$Date >= $$Date:\"{}\"",
                self.from.format("%Y%m%d")
            ));
        }
        let q = question(
            &format!("Read{kind}"),
            kind,
            fetch,
            &inside,
            &only.join(" AND "),
        );
        let text = post(self.at, &q, LONG)?;
        let tag = kind.to_uppercase();
        objects(&text, |t| is_object(t) && t == tag, each)?;
        Ok(text.len())
    }
    /// The company is still open, and still the same one.
    pub fn still(&self) -> Result<()> {
        let now = companies(self.at)?;
        match now.iter().any(|c| c.is(self.company)) {
            true => Ok(()),
            false => Err(Error::Open(format!(
                "“{}” is not open in Tally now. Open it, then try again",
                self.company.name
            ))),
        }
    }
}

/// Nothing but one question for one collection. Tally would also take `Import` here, and change its books.
fn only_asks(q: &str) -> bool {
    let kinds = q.matches("<TYPE").count();
    q.matches("<TALLYREQUEST").count() == 1
        && q.contains("<TALLYREQUEST>Export</TALLYREQUEST><TYPE>Collection</TYPE><ID>")
        && kinds == 2
        && !["<IMPORTDATA", "<TALLYMESSAGE", "<DATA", "ACTION="]
            .iter()
            .any(|w| q.contains(w))
}
const MOST: usize = 1 << 30;
fn post(a: &Address, q: &str, seconds: u64) -> Result<String> {
    if !only_asks(q) {
        return Err(Error::Refused("only questions go to Tally".into()));
    }
    let (host, port, at) = (&a.host, a.port.unwrap_or(PORT), place(a));
    let away = |e: std::io::Error| {
        match e.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => Error::Timeout(format!(
            "Tally on {at} takes the question but does not answer. It answers nobody while a message or a \
             half-entered form stands on its screen, or while it is busy: look at Tally, then try again"
        )),
        _ => Error::Open(format!(
            "Tally does not answer on {at} ({e}). Is Tally open on that computer? In Tally: F1 (Help) > Settings > \
             Connectivity > Client/Server configuration: Tally acts as Both, port {port}"
        )),
    }
    };
    let to: Vec<_> = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(away)?
        .collect();
    // `localhost` is often two addresses, and Tally listens on one
    let mut con = Err(std::io::Error::from(std::io::ErrorKind::NotFound));
    for x in &to {
        con = TcpStream::connect_timeout(x, Duration::from_secs(5)).map_err(|e| match e.kind() {
            std::io::ErrorKind::TimedOut => std::io::Error::other("no answer from that computer"),
            _ => e,
        });
        if con.is_ok() {
            break;
        }
    }
    let mut con = con.map_err(away)?;
    let wait = Some(Duration::from_secs(seconds));
    con.set_read_timeout(wait).map_err(away)?;
    con.set_write_timeout(wait).map_err(away)?;
    // only a question in UTF-16 is answered with every letter in its place
    let body: Vec<u8> = [0xFF, 0xFE]
        .into_iter()
        .chain(q.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let head = format!(
        "POST / HTTP/1.1\r\nHost: {at}\r\nContent-Type: text/xml; charset=utf-16\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    con.write_all(head.as_bytes()).map_err(away)?;
    con.write_all(&body).map_err(away)?;
    let body = answer(&mut con, seconds, &at, &away)?;
    let text = crate::folder::decode(&body);
    if let Some(i) = text.find("<LINEERROR>") {
        let e = text[i + 11..].split('<').next().unwrap_or("");
        return Err(Error::Database(format!(
            "Tally says: {}",
            said(&spelled(e))
        )));
    }
    let end = text.trim_end().trim_end_matches('\0').trim_end();
    if !end.contains("<ENVELOPE") {
        return Err(Error::Open(format!("what answers on {at} is not Tally")));
    }
    if !end.ends_with("</ENVELOPE>") {
        return Err(broke_off());
    }
    if text.contains("<STATUS>0</STATUS>") {
        return Err(Error::Database("Tally did not take the question".into()));
    }
    Ok(text)
}
fn broke_off() -> Error {
    Error::Timeout(
        "Tally's answer broke off in the middle; nothing of it was used. Try again".into(),
    )
}
/// The body of the answer, whole. Tally may keep the line open after it, so its length is watched.
fn answer(
    con: &mut TcpStream,
    seconds: u64,
    at: &str,
    away: &dyn Fn(std::io::Error) -> Error,
) -> Result<Vec<u8>> {
    let end = Instant::now() + Duration::from_secs(seconds * 2);
    let mut all = Vec::new();
    let mut buf = vec![0u8; 1 << 16];
    // where the body begins, its length, and whether it comes in chunks
    let mut head: Option<(usize, Option<usize>, bool)> = None;
    let mut body = Vec::new();
    let mut next = 0;
    loop {
        let n = match con.read(&mut buf) {
            Err(_) if head.is_some() => return Err(broke_off()),
            n => n.map_err(away)?,
        };
        all.extend_from_slice(&buf[..n]);
        if all.len() > MOST || Instant::now() > end {
            return Err(Error::Timeout("Tally's answer is too long".into()));
        }
        if head.is_none() {
            if let Some(i) = all.windows(4).position(|w| w == b"\r\n\r\n") {
                let text = String::from_utf8_lossy(&all[..i]).to_lowercase();
                let field = |k: &str| {
                    text.lines()
                        .find_map(|l| Some(l.strip_prefix(k)?.trim().to_string()))
                };
                let first = text.lines().next().unwrap_or("");
                if !first.starts_with("http/") {
                    return Err(Error::Open(format!("what answers on {at} is not Tally")));
                }
                if !first.contains(" 200") {
                    return Err(Error::Database("Tally refused the question".into()));
                }
                let long = field("content-length:").and_then(|v| v.parse().ok());
                let chunked = field("transfer-encoding:").is_some_and(|v| v.contains("chunked"));
                head = Some((i + 4, long, chunked));
                next = i + 4;
            }
        }
        match head {
            Some((_, _, true)) => {
                while let Some(i) = all[next..].windows(2).position(|w| w == b"\r\n") {
                    let size = String::from_utf8_lossy(&all[next..next + i]);
                    let size = size.split(';').next().unwrap_or("").trim();
                    let size = usize::from_str_radix(size, 16).map_err(|_| broke_off())?;
                    if size == 0 {
                        return Ok(body);
                    }
                    let from = next + i + 2;
                    let Some(part) = all.get(from..from.saturating_add(size)) else {
                        break;
                    };
                    body.extend_from_slice(part);
                    next = from + size + 2;
                    if next > all.len() {
                        // the line end after the chunk is still to come
                        let more = next - all.len();
                        let mut rest = vec![0u8; more];
                        con.read_exact(&mut rest).map_err(|_| broke_off())?;
                        all.extend(rest);
                    }
                }
            }
            Some((from, Some(long), _)) if all.len() >= from + long => {
                return Ok(all[from..from + long].to_vec());
            }
            _ => {}
        }
        if n == 0 {
            return match head {
                Some((from, None, false)) => Ok(all.split_off(from)),
                Some(_) => Err(broke_off()),
                None if all.is_empty() => Err(broke_off()),
                None => Err(Error::Open(format!("what answers on {at} is not Tally"))),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nothing_but_questions() {
        let name = "A & Sons</SVCURRENTCOMPANY><TALLYREQUEST>Import</TALLYREQUEST>";
        let inside = format!("<SVCURRENTCOMPANY>{}</SVCURRENTCOMPANY>", escape(name));
        let q = question("X", "Voucher", "GUID", &inside, "$AlterID > 5");
        assert!(only_asks(&q), "{q}");
        assert!(q.contains("$AlterID &gt; 5"));
        assert!(!only_asks(&q.replace(">Export<", ">Import<")));
        assert!(!only_asks(&q.replace(">Export<", ">Execute<")));
        assert!(!only_asks(
            &q.replace("Collection</TYPE><ID>", "Function</TYPE><ID>")
        ));
        assert!(!only_asks(&format!("{q}{q}")));
        let more = question("X", "Voucher", "GUID", &format!("<X>{name}"), "");
        assert!(!only_asks(&more));
    }
}
