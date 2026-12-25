//! What Tally gave, object by object, so that a day later only the new and altered vouchers are read again.
//!
//! Tally does not say which vouchers were deleted, and an answer can be short without a word. So the books
//! are counted first: the GUID, AlterID and date of every voucher. What is kept but not counted is gone, what is
//! counted but not kept is fetched, and it must all arrive. The tables are laid out anew from everything kept.
use super::port::{choose, companies, Books, Company};
use super::xml::{objects, Node};
use super::{day, guid_of, is_object, name_of, Tally, MASTERS};
use crate::addr::Address;
use crate::folder::Raw;
use crate::lite;
use crate::{Error, Result};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use flate2::{read::DeflateDecoder, write::DeflateEncoder, Compression};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

/// Another number: everything is read again, because other fields are asked for.
const VERSION: u32 = 1;
/// AlterIDs that are counted in one question.
const COUNTED: i64 = 8192;
/// Days after which the books are counted again though Tally's marks say that nothing changed.
const COUNT_AFTER: i64 = 7;
/// Vouchers of the first question; then as many as Tally gives in a few seconds.
const FIRST: usize = 50;
const SECONDS: f64 = 8.0;

/// What a reading brought.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Changes {
    pub company: String,
    /// Everything was read, not only what is new.
    pub all: bool,
    pub vouchers: u64,
    pub new: u64,
    pub altered: u64,
    pub gone: u64,
    /// Ledgers, items and other masters that are new, altered or gone.
    pub masters: u64,
    /// The dates of altered and deleted vouchers, and of new ones.
    pub days: BTreeSet<NaiveDate>,
    pub seconds: f64,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Note {
    version: u32,
    company: Company,
    from: Option<NaiveDate>,
    /// Tally's marks when the last complete reading began.
    marks: Option<(Option<i64>, Option<i64>)>,
    counted: Option<DateTime<Utc>>,
    /// Columns beyond the usual ones that were given out: they stay, even when they are empty one day.
    more: Vec<String>,
}
pub(crate) struct Kept {
    con: Connection,
    note: Note,
    /// Of files: the company they say they are of.
    company: Option<String>,
    files: i64,
}
fn lost(e: impl std::fmt::Display) -> Error {
    Error::Open(format!("what was read from Tally could not be kept: {e}"))
}
/// One line of a count.
struct Line {
    alter: i64,
    day: String,
    number: String,
}
fn line_of(n: &Node) -> Line {
    Line {
        alter: n.get("ALTERID").parse().unwrap_or(0),
        day: day(n.get("DATE")).map_or(String::new(), |d| d.to_string()),
        // a type that renumbers its vouchers changes numbers without a word
        number: match n.tag.as_str() {
            "VOUCHER" => n.get("VOUCHERNUMBER").to_string(),
            _ => name_of(n),
        },
    }
}

impl Kept {
    /// Kept only as long as the work lasts.
    pub fn nowhere() -> Result<Kept> {
        Kept::new(Connection::open("").map_err(lost)?)
    }
    fn at(path: &Path) -> Result<Kept> {
        let con = lite::create(path).map_err(lost)?;
        con.busy_timeout(Duration::from_secs(5)).map_err(lost)?;
        Kept::new(con)
    }
    fn new(con: Connection) -> Result<Kept> {
        con.execute_batch(
            "CREATE TABLE IF NOT EXISTS object (kind TEXT, key TEXT, alter_id INTEGER, day TEXT, number TEXT, body BLOB, PRIMARY KEY (kind, key));
             CREATE TABLE IF NOT EXISTS note (doc TEXT)",
        )
        .map_err(lost)?;
        let doc: Option<String> = con
            .query_row("SELECT doc FROM note", [], |r| r.get(0))
            .optional()
            .map_err(lost)?;
        let note = doc.and_then(|d| serde_json::from_str(&d).ok());
        Ok(Kept {
            con,
            note: note.unwrap_or_default(),
            company: None,
            files: 0,
        })
    }
    fn save(&self) -> Result<()> {
        let tx = self.con.unchecked_transaction().map_err(lost)?;
        tx.execute("DELETE FROM note", []).map_err(lost)?;
        let doc = serde_json::to_string(&self.note).map_err(lost)?;
        tx.execute("INSERT INTO note VALUES (?1)", [doc])
            .map_err(lost)?;
        tx.commit().map_err(lost)
    }
    pub fn is_empty(&self) -> Result<bool> {
        let any = self
            .con
            .query_row("SELECT 1 FROM object LIMIT 1", [], |_| Ok(()));
        Ok(any.optional().map_err(lost)?.is_none())
    }
    /// Of two states of one object the later one stays: the higher AlterID, or the later file.
    fn put(c: &Connection, n: &Node, key: &str) -> Result<()> {
        let l = line_of(n);
        let mut pack = DeflateEncoder::new(Vec::new(), Compression::fast());
        serde_json::to_writer(&mut pack, n).map_err(lost)?;
        let body = pack.finish().map_err(lost)?;
        c.prepare_cached(
            "INSERT INTO object VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT (kind, key) DO UPDATE SET
             alter_id = excluded.alter_id, day = excluded.day, number = excluded.number, body = excluded.body
             WHERE excluded.alter_id >= object.alter_id",
        )
        .and_then(|mut s| s.execute(params![n.tag, key, l.alter, l.day, l.number, body]))
        .map(|_| ())
        .map_err(lost)
    }
    /// Take in one exported file.
    pub fn file(&mut self, text: &str) -> Result<()> {
        let tx = self.con.unchecked_transaction().map_err(lost)?;
        let files = &mut self.files;
        let mut any = false;
        let of = objects(text, is_object, &mut |n| {
            any = true;
            let key = match guid_of(&n) {
                "" if n.tag == "VOUCHER" => {
                    *files += 1;
                    format!("without {files:09}")
                }
                "" => name_of(&n).to_uppercase(),
                g => g.to_string(),
            };
            match n.tag != "VOUCHER" && name_of(&n).is_empty() {
                true => Ok(()),
                false => Kept::put(&tx, &n, &key),
            }
        })?;
        tx.commit().map_err(lost)?;
        if let Some(of) = of.filter(|_| any) {
            let first = self.company.get_or_insert_with(|| of.clone());
            if first.to_lowercase() != of.to_lowercase() {
                return Err(Error::Open(format!(
                    "this export is of “{of}”, and another file here is of “{first}”. Keep the exports of one company in a folder"
                )));
            }
        }
        Ok(())
    }
    /// The tables with everything that is kept.
    pub fn tables(&self) -> Result<Vec<Raw>> {
        let mut t = Tally::default();
        for m in &self.note.more {
            if let Some((table, column)) = m.split_once('.') {
                t.expect(table, column);
            }
        }
        let mut ask = self
            .con
            .prepare("SELECT body FROM object WHERE kind = ?1 ORDER BY day, key")
            .map_err(lost)?;
        for kind in MASTERS.iter().map(|m| m.0).chain(["VOUCHER"]) {
            let mut rows = ask.query([kind]).map_err(lost)?;
            while let Some(r) = rows.next().map_err(lost)? {
                let body = r.get_ref(0).map_err(lost)?;
                let mut text = String::new();
                DeflateDecoder::new(body.as_blob().map_err(lost)?)
                    .read_to_string(&mut text)
                    .map_err(lost)?;
                t.object(&serde_json::from_str(&text).map_err(lost)?);
            }
        }
        Ok(t.done())
    }

    /// Bring what is kept up to what the running program has. `anew`: forget all and read everything.
    pub fn renew(
        &mut self,
        a: &Address,
        anew: bool,
        tell: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Changes> {
        let t = Instant::now();
        let open = companies(a)?;
        let c = choose(a, &open)?;
        let was = &self.note.company;
        let known = !anew && !was.guid.is_empty();
        if known && !c.is(was) {
            return Err(Error::Open(format!(
                "“{}” in Tally is not the set of books that was read before (“{}”, from {}). Open the right one in Tally; if this one is meant, set it up anew",
                c.name,
                was.name,
                was.books_from.map_or("?".into(), |d| d.format("%d/%m/%Y").to_string())
            )));
        }
        let from = match a.option("from") {
            None => None,
            Some(s) => Some(
                s.parse::<NaiveDate>()
                    .map_err(|_| Error::Open("from must be yyyy-mm-dd".into()))?,
            ),
        };
        let from = from.max(c.books_from);
        // a backup that was restored has lower marks: what was entered after it is gone
        let back = |now: Option<i64>, then: Option<i64>| then.is_some_and(|t| now.unwrap_or(0) < t);
        let restored =
            (self.note.marks).is_some_and(|m| back(c.vouchers, m.0) || back(c.masters, m.1));
        if !known || self.note.version != VERSION || self.note.from != from || restored {
            self.con.execute("DELETE FROM object", []).map_err(lost)?;
            self.note = Note {
                version: VERSION,
                company: c.clone(),
                from,
                ..Note::default()
            };
            self.save()?;
        }
        let mut out = Changes {
            company: c.name.clone(),
            all: self.note.marks.is_none(),
            ..Changes::default()
        };
        let today = Utc::now().date_naive();
        let end = c.last_voucher.unwrap_or(today).max(today);
        let year = end.year() + i32::from(end.month() > 3);
        let books = Books {
            at: a,
            company: &c,
            from: from.unwrap_or_default(),
            // an unlicensed Tally knows only the first two days and the last day of a month
            to: NaiveDate::from_ymd_opt(year, 3, 31).unwrap_or(end),
        };
        let stale = (self.note.counted).is_none_or(|t| (Utc::now() - t).num_days() >= COUNT_AFTER);
        let (v, m) = self.note.marks.unwrap_or_default();
        let same = |now: Option<i64>, then: Option<i64>| !stale && now.is_some() && now == then;
        // openings move with the vouchers when the books are read from a later day than they begin
        let later = from > c.books_from;
        if !same(c.masters, m) || later && !same(c.vouchers, v) {
            for (tag, kind, _) in MASTERS {
                if !tell(&format!("{} from Tally", said_of(tag))) {
                    return Err(Error::Stopped);
                }
                let fetch = match tag {
                    "LEDGER" => {
                        "*, BILLALLOCATIONS.*, LEDGSTREGDETAILS.*, HSNDETAILS.*, GSTDETAILS.*"
                    }
                    "STOCKITEM" => "*, BATCHALLOCATIONS.*, HSNDETAILS.*, GSTDETAILS.*",
                    "GROUP" | "STOCKGROUP" => "*, HSNDETAILS.*, GSTDETAILS.*",
                    _ => "*",
                };
                let again = later && matches!(tag, "LEDGER" | "STOCKITEM");
                let n = self.level(&books, tag, kind, fetch, c.masters, again, tell)?;
                out.masters += n.new + n.altered + n.gone;
            }
        }
        if !same(c.vouchers, v) {
            // the wide form: with single fields named, Tally gives wrong bill types and no cost centres
            let fetch = "*, ALLLEDGERENTRIES.*, ALLINVENTORYENTRIES.*";
            let n = self.level(&books, "VOUCHER", "Voucher", fetch, c.vouchers, false, tell)?;
            (out.new, out.altered, out.gone, out.days) = (n.new, n.altered, n.gone, n.days);
        }
        books.still()?;
        self.note.company = c.clone();
        self.note.marks = Some((c.vouchers, c.masters));
        if stale {
            self.note.counted = Some(Utc::now());
        }
        self.save()?;
        let all = "SELECT count(*) FROM object WHERE kind = 'VOUCHER'";
        let all: i64 = self.con.query_row(all, [], |r| r.get(0)).map_err(lost)?;
        out.vouchers = all as u64;
        out.seconds = t.elapsed().as_secs_f64();
        Ok(out)
    }
    /// All objects of one kind, counted and fetched until what is kept is what Tally counts.
    #[allow(clippy::too_many_arguments)]
    fn level(
        &mut self,
        books: &Books,
        tag: &str,
        kind: &str,
        fetch: &str,
        mark: Option<i64>,
        again: bool,
        tell: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Changes> {
        let mut out = Changes::default();
        let mut size = FIRST;
        let mut fresh = again;
        for _ in 0..4 {
            let there = count(books, tag, kind, mark, tell)?;
            let here = self.lines(tag)?;
            let gone: Vec<&String> = here.keys().filter(|k| !there.contains_key(*k)).collect();
            if !gone.is_empty() {
                books.still()?;
                // a short answer must not pass for deleted vouchers
                let more = count(books, tag, kind, mark, tell)?;
                if gone.iter().any(|k| more.contains_key(*k)) {
                    continue;
                }
                let tx = self.con.unchecked_transaction().map_err(lost)?;
                for k in &gone {
                    tx.execute("DELETE FROM object WHERE kind = ?1 AND key = ?2", [tag, k])
                        .map_err(lost)?;
                    out.days.extend(here[*k].day.parse::<NaiveDate>().ok());
                }
                tx.commit().map_err(lost)?;
                out.gone += gone.len() as u64;
            }
            let differs = |k: &String, l: &Line| {
                here.get(k)
                    .is_none_or(|h| h.alter < l.alter || (&h.day, &h.number) != (&l.day, &l.number))
            };
            let mut want: Vec<(i64, &String)> = (there.iter())
                .filter(|(k, l)| fresh || differs(k, l))
                .map(|(k, l)| (l.alter, k))
                .collect();
            fresh = false;
            if want.is_empty() {
                return Ok(out);
            }
            want.sort();
            let (all, mut done) = (want.len(), 0);
            let mut missing = 0;
            while done < all {
                let mut end = (done + size).min(all);
                // the time Tally takes goes with the width of the span, not with what is found in it
                while end > done + 1 && want[end - 1].0 - want[done].0 > COUNTED {
                    end = done + (end - done) / 2;
                }
                while end < all && want[end].0 == want[end - 1].0 {
                    end += 1;
                }
                if !tell(&format!(
                    "{}: {} of {all} read from Tally",
                    said_of(tag),
                    done
                )) {
                    return Err(Error::Stopped);
                }
                let part = &want[done..end];
                let begun = Instant::now();
                let tx = self.con.unchecked_transaction().map_err(lost)?;
                let span = (Some(part[0].0 - 1), Some(part[part.len() - 1].0));
                let mut came: HashSet<String> = HashSet::new();
                let bytes = books.read(kind, fetch, span, &mut |n| {
                    let key = guid_of(&n).to_string();
                    if key.is_empty() {
                        return Ok(());
                    }
                    // counted a moment ago with other fields: what comes now is the truth
                    tx.execute(
                        "DELETE FROM object WHERE kind = ?1 AND key = ?2",
                        [tag, &key],
                    )
                    .map_err(lost)?;
                    Kept::put(&tx, &n, &key)?;
                    came.insert(key);
                    Ok(())
                })?;
                tx.commit().map_err(lost)?;
                for (_, k) in part.iter().filter(|p| came.contains(p.1)) {
                    match here.get(*k) {
                        Some(h) => {
                            out.altered += 1;
                            out.days.extend(h.day.parse::<NaiveDate>().ok());
                        }
                        None => out.new += 1,
                    }
                    out.days.extend(there[*k].day.parse::<NaiveDate>().ok());
                }
                missing += part.iter().filter(|p| !came.contains(p.1)).count();
                done = end;
                let took = begun.elapsed().as_secs_f64().max(0.05);
                let by_time = part.len() as f64 * SECONDS / took;
                let by_size = part.len() as f64 * (24 << 20) as f64 / bytes.max(1) as f64;
                size = (by_time.min(by_size) as usize).clamp(10, (size * 3).min(1000));
                // people work in Tally meanwhile
                std::thread::sleep(Duration::from_secs_f64((took / 4.0).min(1.0)));
            }
            // one that did not come was altered or deleted meanwhile: count again
            if missing == 0 {
                return Ok(out);
            }
        }
        Err(Error::Timeout(format!(
            "Tally counts other {} than it gives. If somebody is entering or importing many at the moment, try again later",
            said_of(tag)
        )))
    }
    fn lines(&self, tag: &str) -> Result<HashMap<String, Line>> {
        let mut ask = self
            .con
            .prepare("SELECT key, alter_id, day, number FROM object WHERE kind = ?1")
            .map_err(lost)?;
        let one = |r: &rusqlite::Row| {
            let (alter, day, number) = (r.get(1)?, r.get(2)?, r.get(3)?);
            Ok((r.get(0)?, Line { alter, day, number }))
        };
        let rows = ask.query_map([tag], one).map_err(lost)?;
        rows.collect::<rusqlite::Result<_>>().map_err(lost)
    }
}
fn said_of(tag: &str) -> &'static str {
    match tag {
        "VOUCHER" => "vouchers",
        "LEDGER" => "ledgers",
        "STOCKITEM" => "stock items",
        "GROUP" => "groups",
        "GODOWN" => "godowns",
        "UNIT" => "units",
        "COSTCENTRE" => "cost centres",
        "COSTCATEGORY" => "cost categories",
        "STOCKGROUP" => "stock groups",
        "STOCKCATEGORY" => "stock categories",
        _ => "voucher types",
    }
}
fn count(
    books: &Books,
    tag: &str,
    kind: &str,
    mark: Option<i64>,
    tell: &mut dyn FnMut(&str) -> bool,
) -> Result<HashMap<String, Line>> {
    let mut out = HashMap::new();
    let mut over = 0;
    let wide = tag == "VOUCHER" && mark.is_some_and(|m| m > COUNTED);
    loop {
        let last = !wide || mark.is_none_or(|m| over + COUNTED >= m);
        if !tell(&format!("counting the {}", said_of(tag))) {
            return Err(Error::Stopped);
        }
        let span = match wide {
            // what is entered while this runs has a higher number than the mark
            true => (Some(over), (!last).then_some(over + COUNTED)),
            false => (None, None),
        };
        let fetch = match tag {
            "VOUCHER" => "GUID, ALTERID, DATE, VOUCHERNUMBER",
            _ => "GUID, ALTERID, NAME",
        };
        books.read(kind, fetch, span, &mut |n| {
            match guid_of(&n) {
                "" => {
                    return Err(Error::Database(format!(
                        "Tally counts {} without a GUID",
                        said_of(tag)
                    )))
                }
                g => out.insert(g.to_string(), line_of(&n)),
            };
            Ok(())
        })?;
        if last {
            return Ok(out);
        }
        over += COUNTED;
    }
}
/// What is kept of another set of books goes, so that the next reading begins with this one.
pub fn keep_only(kept: &Path, c: &Company) -> Result<()> {
    if !kept.exists() {
        return Ok(());
    }
    let was = Kept::at(kept)?.note.company;
    match was.guid.is_empty() || c.is(&was) {
        true => Ok(()),
        false => std::fs::remove_file(kept).map_err(lost),
    }
}

/// Bring `kept` up to date with the running program, and lay everything out in the new file `out`. Stopped
/// or broken off, the next call goes on where it was.
pub fn copy(
    a: &Address,
    kept: &Path,
    out: &Path,
    anew: bool,
    tell: &mut dyn FnMut(&str) -> bool,
) -> Result<Changes> {
    let mut k = Kept::at(kept)?;
    let done = k.renew(a, anew, tell)?;
    tell("laying out the tables");
    let raws = k.tables()?;
    let usual = |r: &Raw, i: usize| r.kinds.get(i).is_some_and(|k| k.is_some());
    for r in &raws {
        for i in (0..r.columns.len()).filter(|i| !usual(r, *i)) {
            let name = format!("{}.{}", r.name, r.columns[i]);
            if !k.note.more.contains(&name) {
                k.note.more.push(name);
            }
        }
    }
    let c = lite::create(out).map_err(lost)?;
    c.execute_batch("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF;")
        .map_err(lost)?;
    let ids: Vec<String> = (raws.iter())
        .filter(|r| r.columns.first().is_some_and(|c| c == "voucher_id"))
        .map(|r| r.name.clone())
        .collect();
    let c = crate::folder::lay_out_in(c, raws)?;
    for t in ids {
        let t = lite::quote(&t);
        c.execute_batch(&format!(
            "CREATE INDEX {} ON {t} (voucher_id)",
            lite::quote(&format!("way {t}"))
        ))
        .map_err(lost)?;
    }
    c.execute_batch("CREATE INDEX \"way date\" ON voucher (date); ANALYZE")
        .map_err(lost)?;
    k.save()?;
    Ok(done)
}
