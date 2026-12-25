//! A copy of a server in one SQLite file, made slowly and in small questions, to write definitions on.
//!
//! The planning is that of the daily copy (`crate::plan`) and so is the writing (`crate::lite`). What differs: the
//! tables are chosen by a person, not by the workbooks; rows go to the disk as they come, newest first; and the
//! work can stop at any moment and go on where it was. The file is called `NAME.part` until it is complete.
use crate::lite::{self, quote, value, Forms};
use crate::plan::{self, Hints, How, Progress};
use crate::{
    Access, Catalog, Dialect, Error, Filter, Limits, Read, Result, Rows, Source, TableInfo,
};
use chrono::{DateTime, Datelike, Days, NaiveDate, NaiveTime, Utc};
use model::{Kind, Link, Value};
use rusqlite::types::Value as Lite;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Up to here a table is copied whole, however old its rows are.
const BIG_ROWS: u64 = 200_000;
const BIG_BYTES: u64 = 256 << 20;
/// Rows of one question, at most.
const PAGE: usize = 50_000;
/// Headers whose lines are asked for at once.
const HEADERS: usize = 500;
/// A table the server would have to go through from end to end is left alone above this.
const SCAN_ROWS: u64 = 1_000_000;
/// Seconds before a lost connection is tried again.
const TRIES: [u64; 3] = [5, 20, 60];

/// The limits, as a person sets them.
#[derive(Clone, Debug)]
pub struct Want {
    /// The tables; empty: all of them.
    pub tables: Vec<String>,
    /// Columns that stay behind besides those with passwords: `Table.Column`.
    pub leave: Vec<String>,
    /// Tables that may be read from end to end though they are big.
    pub whole: Vec<String>,
    /// Big tables: only rows from this day on, and a few weeks before it.
    pub from: NaiveDate,
    pub today: NaiveDate,
    /// Rows of one table.
    pub rows: u64,
    /// Bytes of the whole copy.
    pub bytes: u64,
    /// For one question.
    pub seconds: u32,
    /// Rest after each question.
    pub pause: f64,
    /// Hours in which nothing is asked; they may pass midnight.
    pub hours: Vec<(NaiveTime, NaiveTime)>,
}
impl Default for Want {
    fn default() -> Want {
        Want {
            tables: vec![],
            leave: vec![],
            whole: vec![],
            from: NaiveDate::from_ymd_opt(1970, 1, 1).unwrap_or_default(),
            today: Utc::now().date_naive(),
            rows: 2_000_000,
            bytes: 4 << 30,
            seconds: 60,
            pause: 0.5,
            hours: vec![],
        }
    }
}
/// The end of the quiet hours that hold now.
fn shut(hours: &[(NaiveTime, NaiveTime)], t: NaiveTime) -> Option<NaiveTime> {
    hours
        .iter()
        .find(|(a, z)| {
            if a <= z {
                *a <= t && t < *z
            } else {
                t >= *a || t < *z
            }
        })
        .map(|h| h.1)
}

/// What the copy holds; written beside it as `NAME.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Held {
    /// Which database, without the password.
    pub of: String,
    pub begun: DateTime<Utc>,
    pub ended: Option<DateTime<Utc>>,
    pub tables: Vec<Part>,
    /// Tables that are not here, and why.
    pub left: Vec<(String, String)>,
    /// Columns with passwords, never read, and those a person left out.
    pub secret: Vec<String>,
    pub leave: Vec<String>,
    links: Vec<Link>,
    /// Rows of the first table of each link whose headers were looked for.
    looked: Vec<i64>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    /// As the server calls it: `dbo.Orders`; in the copy it is `Orders`.
    pub name: String,
    pub table: String,
    how: Option<How>,
    /// The whole-number key or the date by which it is read in pieces: name, whether it is a date, first and
    /// next last.
    by: Option<(String, bool, i64, i64)>,
    /// How wide the next piece is.
    wide: i64,
    /// Rows the server says it has.
    pub there: Option<u64>,
    pub rows: u64,
    pub bytes: u64,
    /// The rows of its own days, keys or whole are here.
    done: bool,
    /// Headers whose lines are here, as row numbers of the copy.
    lines: i64,
    /// They lie in the order of the server.
    sorted: bool,
    /// Every row is here.
    pub all: bool,
    /// Which rows are here, for people.
    pub which: String,
    /// Something is missing that should be here.
    pub short: Option<String>,
}

/// Opens the server, again when the connection was lost.
pub type Opener<'a> = dyn Fn() -> Result<Box<dyn Source>> + Sync + 'a;

/// A server that is asked politely: a rest after each question, nothing in the hours it is needed, no
/// passwords, and a lost connection is opened again.
pub struct Gentle<'a> {
    s: Option<Box<dyn Source>>,
    open: &'a Opener<'a>,
    of: String,
    dialect: Dialect,
    limits: Limits,
    pause: f64,
    hours: Vec<(NaiveTime, NaiveTime)>,
    clock: &'a (dyn Fn() -> NaiveTime + Sync),
    say: &'a (dyn Fn(&str) + Sync),
    leave: HashSet<String>,
    cat: Option<Catalog>,
    pub secret: Vec<String>,
    pub left: Vec<String>,
}
impl<'a> Gentle<'a> {
    pub fn new(
        open: &'a Opener<'a>,
        clock: &'a (dyn Fn() -> NaiveTime + Sync),
        say: &'a (dyn Fn(&str) + Sync),
        want: &Want,
    ) -> Result<Gentle<'a>> {
        let mut g = Gentle {
            s: None,
            open,
            of: String::new(),
            dialect: Dialect::Sqlite,
            limits: Limits {
                seconds: want.seconds.max(1),
                ..Limits::default()
            },
            pause: want.pause.max(0.0),
            hours: want.hours.clone(),
            clock,
            say,
            leave: want.leave.iter().map(|c| c.to_lowercase()).collect(),
            cat: None,
            secret: vec![],
            left: vec![],
        };
        g.wait();
        let s = (g.open)()?;
        (g.of, g.dialect) = (s.describe(), s.dialect());
        g.s = Some(s);
        Ok(g)
    }
    fn wait(&mut self) {
        let mut told = false;
        while let Some(end) = shut(&self.hours, (self.clock)()) {
            if !told {
                (self.say)(&format!(
                    "Resting until {}: the server is left alone in these hours",
                    end.format("%H:%M")
                ));
                // an idle connection is a guest too
                (self.s, told) = (None, true);
            }
            std::thread::sleep(Duration::from_secs(20));
        }
    }
    fn go<T>(&mut self, f: &mut dyn FnMut(&mut dyn Source) -> Result<T>) -> Result<T> {
        let mut tries = TRIES.iter();
        loop {
            self.wait();
            let r = match &mut self.s {
                Some(s) => Ok(s),
                None => (self.open)().map(|s| self.s.insert(s)),
            };
            let lost = match r {
                Ok(s) => {
                    *s.limits() = self.limits;
                    match f(s.as_mut()) {
                        Err(e @ Error::Open(_)) => e,
                        r => return r,
                    }
                }
                Err(e @ Error::Open(_)) => e,
                Err(e) => return Err(e),
            };
            self.s = None;
            let Some(n) = tries.next() else {
                return Err(lost);
            };
            (self.say)(&format!(
                "The connection was lost ({lost}); again in {n} seconds"
            ));
            std::thread::sleep(Duration::from_secs(*n));
        }
    }
    fn hidden(&self, t: &TableInfo, c: &str) -> bool {
        let both = |n: &str| self.leave.contains(&format!("{n}.{c}").to_lowercase());
        both(&t.name) || both(&t.table)
    }
}
impl Source for Gentle<'_> {
    fn dialect(&self) -> Dialect {
        self.dialect
    }
    fn describe(&self) -> String {
        self.of.clone()
    }
    fn notice(&self) -> Option<String> {
        self.s.as_ref().and_then(|s| s.notice())
    }
    fn access(&mut self) -> Result<Access> {
        self.go(&mut |s| s.access())
    }
    fn limits(&mut self) -> &mut Limits {
        &mut self.limits
    }
    /// Without the columns that stay behind, so nobody who plans or reads by it can ask for them.
    fn catalog(&mut self) -> Result<Catalog> {
        if let Some(c) = &self.cat {
            return Ok(c.clone());
        }
        let mut cat = self.go(&mut |s| s.catalog())?;
        let (mut secret, mut left) = (vec![], vec![]);
        for t in &mut cat.tables {
            let all = std::mem::take(&mut t.columns);
            for c in all {
                if lite::secret(&c) {
                    secret.push(format!("{}.{}", t.name, c.name));
                } else if self.hidden(t, &c.name) {
                    left.push(format!("{}.{}", t.name, c.name));
                } else {
                    t.columns.push(c);
                }
            }
            let here: HashSet<&String> = t.columns.iter().map(|c| &c.name).collect();
            t.indexes
                .retain(|i| i.first().is_some_and(|c| here.contains(c)));
        }
        let mut links = std::mem::take(&mut cat.links);
        links.retain(|l| {
            let here = |t: &str, c: &[String]| {
                let t = cat.table(t);
                t.is_some_and(|t| c.iter().all(|c| t.column(c).is_some()))
            };
            here(&l.from_table, &l.from_columns) && here(&l.to_table, &l.to_columns)
        });
        cat.links = links;
        (self.secret, self.left) = (secret, left);
        self.cat = Some(cat.clone());
        Ok(cat)
    }
    fn read(&mut self, what: &Read) -> Result<Rows> {
        let cat = self.catalog()?;
        let t = cat
            .table(&what.table)
            .ok_or_else(|| Error::Unknown(format!("table {}", what.table)))?;
        let mut what = what.clone();
        if what.columns.is_empty() {
            what.columns = t.columns.iter().map(|c| c.name.clone()).collect();
        }
        if what.columns.is_empty() {
            return Err(Error::Refused(format!(
                "{} has only columns with passwords",
                t.name
            )));
        }
        for c in &what.columns {
            if t.column(c).is_none() {
                return Err(Error::Refused(format!("{}.{c} is not read", t.name)));
            }
        }
        let r = self.go(&mut |s| s.read(&what));
        // looking something up costs the server little
        let small = r
            .as_ref()
            .is_ok_and(|r| r.table.rows <= 1000 && r.seconds < 0.2);
        let rest = if small { self.pause / 10.0 } else { self.pause };
        std::thread::sleep(Duration::from_secs_f64(rest.min(600.0)));
        r
    }
    fn select(&mut self, _: &str, _: NaiveDate, _: NaiveDate) -> Result<Rows> {
        Err(Error::Refused("only tables are copied".into()))
    }
}

const STATE: &str = "_copy_state";
fn lost(e: rusqlite::Error) -> Error {
    Error::Open(format!("the copy could not be written: {e}"))
}
fn odd(e: impl std::fmt::Display) -> Error {
    Error::Open(format!("the copy could not be written: {e}"))
}
pub fn beside(out: &Path, end: &str) -> PathBuf {
    let mut n = out.as_os_str().to_owned();
    n.push(end);
    PathBuf::from(n)
}

struct Copy<'a, 'b> {
    s: &'a mut Gentle<'b>,
    cat: Catalog,
    c: Connection,
    h: Held,
    want: &'a Want,
    tell: &'a mut dyn FnMut(&Progress) -> bool,
    started: Instant,
}

/// Make the copy, or go on with the one begun, or add tables to a finished one.
pub fn keep(
    s: &mut Gentle,
    out: &Path,
    want: &Want,
    tell: &mut dyn FnMut(&Progress) -> bool,
) -> Result<Held> {
    let part = beside(out, ".part");
    if out.exists() {
        let known = std::fs::read(beside(out, ".json")).ok();
        let held: Held = known
            .and_then(|b| serde_json::from_slice(&b).ok())
            .ok_or_else(|| {
                Error::Open(format!(
                    "{} is there already and is no copy made here",
                    out.display()
                ))
            })?;
        if part.exists() {
            return Err(Error::Open(format!(
                "both {} and {} are there: remove one",
                out.display(),
                part.display()
            )));
        }
        if held.of != s.describe() {
            return Err(Error::Open(format!(
                "{} is a copy of {}",
                out.display(),
                held.of
            )));
        }
        std::fs::rename(out, &part).map_err(odd)?;
        let c = Connection::open(&part).map_err(lost)?;
        store(&c, &held).map_err(lost)?;
    }
    let c = lite::create(&part).map_err(lost)?;
    c.execute_batch("PRAGMA synchronous=NORMAL; PRAGMA cache_size=-100000;")
        .map_err(lost)?;
    let h = load(&c).map_err(lost)?;
    if let Some(h) = &h {
        if h.of != s.describe() {
            return Err(Error::Open(format!(
                "{} is a copy of {}",
                part.display(),
                h.of
            )));
        }
    }
    let cat = s.catalog()?;
    let mut k = Copy {
        cat,
        c,
        h: h.unwrap_or_else(|| Held {
            of: s.describe(),
            begun: Utc::now(),
            ..Held::default()
        }),
        s,
        want,
        tell,
        started: Instant::now(),
    };
    k.plan()?;
    k.all()?;
    let mut h = k.h;
    h.ended = Some(Utc::now());
    k.c.execute_batch(&format!("DROP TABLE {STATE}; ANALYZE; VACUUM"))
        .map_err(lost)?;
    k.c.close().map_err(|e| lost(e.1))?;
    std::fs::write(
        beside(out, ".json"),
        serde_json::to_vec_pretty(&h).map_err(odd)?,
    )
    .map_err(odd)?;
    std::fs::rename(&part, out).map_err(odd)?;
    Ok(h)
}
fn store(c: &Connection, h: &Held) -> rusqlite::Result<()> {
    c.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS {STATE} (n INTEGER PRIMARY KEY, doc TEXT)"
    ))?;
    let mut head = h.clone();
    let parts = std::mem::take(&mut head.tables);
    let mut put = c.prepare(&format!("INSERT OR REPLACE INTO {STATE} VALUES (?1, ?2)"))?;
    put.execute((0, serde_json::json!(head).to_string()))?;
    for (i, p) in parts.iter().enumerate() {
        put.execute((i as i64 + 1, serde_json::json!(p).to_string()))?;
    }
    Ok(())
}
fn load(c: &Connection) -> rusqlite::Result<Option<Held>> {
    let there = "SELECT 1 FROM sqlite_master WHERE name = ?1";
    if c.query_row(there, [STATE], |_| Ok(()))
        .optional()?
        .is_none()
    {
        return Ok(None);
    }
    let mut q = c.prepare(&format!("SELECT doc FROM {STATE} ORDER BY n"))?;
    let docs = q
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut docs = docs.iter();
    let head = docs
        .next()
        .and_then(|d| serde_json::from_str::<Held>(d).ok());
    Ok(head.map(|mut h| {
        h.tables = docs.filter_map(|d| serde_json::from_str(d).ok()).collect();
        h
    }))
}

fn number(d: NaiveDate) -> i64 {
    d.num_days_from_ce() as i64
}
fn day(n: i64) -> NaiveDate {
    i32::try_from(n)
        .ok()
        .and_then(NaiveDate::from_num_days_from_ce_opt)
        .unwrap_or(NaiveDate::MAX)
}
/// The first column of the key, when it is a whole number: a table can be read by it in pieces.
fn step_by(t: &TableInfo) -> Option<String> {
    let c = t.indexes.iter().find_map(|i| t.column(i.first()?));
    let lead = |c: &&crate::ColumnInfo| c.primary_key && c.kind == Kind::Int;
    let first = |n: &str| t.indexes.iter().any(|i| i.first().is_some_and(|x| x == n));
    c.filter(lead)
        .or_else(|| t.columns.iter().filter(lead).find(|c| first(&c.name)))
        .map(|c| c.name.clone())
}
fn small(t: &TableInfo) -> bool {
    t.rows.is_some_and(|n| n <= BIG_ROWS) && t.bytes.unwrap_or(0) <= BIG_BYTES
}
/// Not the server's fault nor the table's: going on would only repeat it.
fn stops(e: &Error) -> bool {
    matches!(
        e,
        Error::Stopped
            | Error::Open(_)
            | Error::Login(_)
            | Error::Certificate(_)
            | Error::OldEncryption(_)
    )
}

impl Copy<'_, '_> {
    /// The tables asked for that are not in the copy yet.
    fn chosen(&mut self) -> Result<Vec<TableInfo>> {
        let mut out: Vec<TableInfo> = vec![];
        let named = !self.want.tables.is_empty();
        if named {
            for n in &self.want.tables {
                let Some(t) = self.cat.table(n) else {
                    let same = |t: &&TableInfo| t.table.eq_ignore_ascii_case(n);
                    let same: Vec<_> = self
                        .cat
                        .tables
                        .iter()
                        .filter(same)
                        .map(|t| t.name.as_str())
                        .collect();
                    return Err(Error::Unknown(match same.is_empty() {
                        true => format!("table {n}"),
                        false => format!("which table {n}: {}", same.join(" or ")),
                    }));
                };
                out.push(t.clone());
            }
        } else {
            out = self
                .cat
                .tables
                .iter()
                .filter(|t| !t.view)
                .cloned()
                .collect();
        }
        let mut seen: HashMap<String, String> = HashMap::new();
        for p in &self.h.tables {
            seen.insert(p.table.to_lowercase(), p.name.clone());
        }
        let known: HashSet<String> = self.h.tables.iter().map(|p| p.name.clone()).collect();
        out.retain(|t| !known.contains(&t.name));
        // two schemas with one name: the copy has no schemas, and guessing would be wrong half the time
        let mut twice: HashMap<String, usize> = HashMap::new();
        for t in &out {
            *twice.entry(t.table.to_lowercase()).or_default() += 1;
        }
        let mut fine = vec![];
        for t in out {
            let n = t.table.to_lowercase();
            if twice[&n] > 1 || seen.contains_key(&n) {
                let why =
                    "another schema has a table of this name; name the one you want".to_string();
                if named {
                    return Err(Error::Unknown(format!("{}: {why}", t.name)));
                }
                self.miss(&t.name, why);
            } else if t.columns.is_empty() {
                self.miss(&t.name, "no column of it can be read".into());
            } else {
                fine.push(t);
            }
        }
        Ok(fine)
    }
    fn miss(&mut self, table: &str, why: String) {
        self.h.left.retain(|l| l.0 != table);
        self.h.left.push((table.into(), why));
    }
    fn plan(&mut self) -> Result<()> {
        let new = self.chosen()?;
        let here = |h: &Held, n: &String| h.tables.iter().any(|p| &p.name == n);
        self.h.left.retain(|l| !new.iter().any(|t| t.name == l.0));
        self.h.secret = self.s.secret.clone();
        self.h.leave = self.s.left.clone();
        if new.is_empty() {
            return store(&self.c, &self.h).map_err(lost);
        }
        // tables that are here already are looked at again: new ones may be their lines
        let known = self.h.tables.iter().filter_map(|p| self.cat.table(&p.name));
        let tables: Vec<TableInfo> = known.chain(&new).cloned().collect();
        let ours = |n: &String| tables.iter().any(|t| &t.name == n);
        let cat = Catalog {
            links: (self.cat.links.iter())
                .filter(|l| ours(&l.from_table) && ours(&l.to_table))
                .cloned()
                .collect(),
            tables: tables.clone(),
        };
        let hints = Hints {
            from: Some(self.want.from),
            to: Some(self.want.today),
            values: vec![],
            budget_bytes: self.want.bytes.max(1) as usize,
        };
        let mut plan = plan::plan_copy(self.s, &cat, &hints, self.tell)?;
        for (t, why) in std::mem::take(&mut plan.skipped) {
            if why != plan::EMPTY && new.iter().any(|x| x.name == t) {
                self.miss(&t, why);
            }
        }
        let mut parts = vec![];
        for t in &new {
            if self.h.left.iter().any(|l| l.0 == t.name) {
                continue;
            }
            let step = plan.steps.iter().find(|s| s.table == t.name);
            let yes = self
                .want
                .whole
                .iter()
                .any(|w| w.eq_ignore_ascii_case(&t.name) || w.eq_ignore_ascii_case(&t.table));
            let mut how = step.map_or(How::Whole, |s| s.how.clone());
            let whole = |t: &TableInfo| small(t) || t.view;
            if whole(t) {
                how = How::Whole;
            }
            if let How::LinesOf { link } = &how {
                // lines of a header that comes whole are all lines
                let up = tables.iter().find(|x| x.name == link.to_table);
                if up.is_some_and(whole) && step_by(t).is_some() {
                    how = How::Whole;
                }
            }
            let scans = match &how {
                How::Whole => step_by(t).is_none(),
                How::Days { column, .. } => !plan::leads(t, column),
                How::Keys { .. } => false,
                How::LinesOf { link } => !link.from_columns.iter().any(|c| plan::leads(t, c)),
            };
            if scans && !yes && t.rows.unwrap_or(0) > SCAN_ROWS && self.s.dialect != Dialect::Sqlite
            {
                let n = plan::count(t.rows.unwrap_or(0));
                self.miss(&t.name, format!("{n} rows, and no index leads to its dates: the server would have to go through all of it. The daily copy of the app cannot read it either. --whole {} reads it all the same", t.table));
                continue;
            }
            parts.push(Part {
                name: t.name.clone(),
                table: t.table.clone(),
                there: t.rows,
                how: Some(how),
                ..Part::default()
            });
        }
        let links: Vec<Link> = (plan.links.into_iter())
            .filter(|l| !self.h.links.contains(l))
            .collect();
        self.h.looked.resize(self.h.links.len() + links.len(), 0);
        self.h.links.extend(links);
        let tx = self.c.unchecked_transaction().map_err(lost)?;
        for p in &parts {
            if here(&self.h, &p.name) {
                continue;
            }
            let t = self.cat.table(&p.name).unwrap();
            lite::table(
                &tx,
                &p.table,
                t.columns.iter().map(|c| (c.name.as_str(), c.kind)),
            )
            .map_err(lost)?;
            self.h.tables.push(p.clone());
        }
        store(&tx, &self.h).map_err(lost)?;
        tx.commit().map_err(lost)
    }
    fn say(&mut self, doing: String) -> Result<()> {
        let bytes = self.used();
        let go = (self.tell)(&Progress {
            doing,
            done: self.h.tables.iter().filter(|p| p.done).count(),
            of: self.h.tables.len(),
            rows: self.h.tables.iter().map(|p| p.rows).sum(),
            bytes,
            seconds: self.started.elapsed().as_secs_f64(),
            left: None,
        });
        if go {
            Ok(())
        } else {
            Err(Error::Stopped)
        }
    }
    fn used(&self) -> u64 {
        self.h.tables.iter().map(|p| p.bytes).sum()
    }
    fn save(c: &Connection, i: usize, p: &Part) -> rusqlite::Result<()> {
        c.execute(
            &format!("UPDATE {STATE} SET doc = ?2 WHERE n = ?1"),
            (i as i64 + 1, serde_json::json!(p).to_string()),
        )
        .map(|_| ())
    }
    fn info(&self, i: usize) -> TableInfo {
        self.cat
            .table(&self.h.tables[i].name)
            .cloned()
            .unwrap_or_default()
    }
    fn all(&mut self) -> Result<()> {
        // a table can have gone since the work began
        for i in 0..self.h.tables.len() {
            if self.cat.table(&self.h.tables[i].name).is_none() && !self.h.tables[i].done {
                self.h.tables[i].done = true;
                self.h.tables[i].short = Some("the server does not have it any more".into());
            }
        }
        // small ones first: everything else points at them
        let mut order: Vec<usize> = (0..self.h.tables.len()).collect();
        order.sort_by_key(|i| {
            let p = &self.h.tables[*i];
            let n = match p.how {
                Some(How::Whole) => 0,
                Some(How::LinesOf { .. }) => 2,
                _ => 1,
            };
            (n, p.there.unwrap_or(0))
        });
        for i in &order {
            if self.h.tables[*i].done {
                continue;
            }
            match self.h.tables[*i].how.clone().unwrap_or(How::Whole) {
                How::LinesOf { .. } => self.finish(*i)?,
                how => self.own(*i, how)?,
            }
        }
        // what copied rows point at, the lines of all headers, and what those point at
        for _ in 0..20 {
            let mut more = self.up()?;
            for i in &order {
                if let Some(How::LinesOf { link }) = self.h.tables[*i].how.clone() {
                    more += self.lines(*i, &link)?;
                }
            }
            if more == 0 {
                break;
            }
        }
        for i in 0..self.h.tables.len() {
            self.which(i);
            if !self.h.tables[i].sorted {
                self.sort(i)?;
            }
        }
        store(&self.c, &self.h).map_err(lost)
    }
    /// Pieces came newest first. A SELECT that names no order gets rows as they lie, so they are laid as the
    /// server has them, and as the daily copy has them.
    fn sort(&mut self, i: usize) -> Result<()> {
        self.h.tables[i].sorted = true;
        let (t, p) = (self.info(i), &self.h.tables[i]);
        let mut on: Vec<String> = t
            .columns
            .iter()
            .filter(|c| c.primary_key)
            .map(|c| quote(&c.name))
            .collect();
        match &p.by {
            Some(b) if on.is_empty() => on.push(quote(&b.0)),
            None if !matches!(p.how, Some(How::LinesOf { .. })) => return Ok(()),
            _ => {}
        }
        on.push("rowid".into());
        let on = on.join(", ");
        self.say(format!("putting {} in order", t.name))?;
        let (name, old) = (quote(&t.table), quote(&format!("{STATE} {}", t.table)));
        let tx = self.c.unchecked_transaction().map_err(lost)?;
        tx.execute_batch(&format!("ALTER TABLE {name} RENAME TO {old}"))
            .map_err(lost)?;
        lite::table(
            &tx,
            &t.table,
            t.columns.iter().map(|c| (c.name.as_str(), c.kind)),
        )
        .map_err(lost)?;
        tx.execute_batch(&format!(
            "INSERT INTO {name} SELECT * FROM {old} ORDER BY {on}; DROP TABLE {old};"
        ))
        .map_err(lost)?;
        let here: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
        lite::ways(&tx, &t, &here).map_err(lost)?;
        Self::save(&tx, i, &self.h.tables[i]).map_err(lost)?;
        tx.commit().map_err(lost)
    }
    fn which(&mut self, i: usize) {
        let up = |h: &Held, n: &str| {
            h.tables
                .iter()
                .find(|p| p.name == n)
                .map(|p| p.table.clone())
        };
        let p = &self.h.tables[i];
        let (mut all, which) = match (&p.how, &p.by) {
            (Some(How::Days { column, from, to }), by) => {
                let from = by.as_ref().map_or(*from, |b| day(b.3 + 1).max(*from));
                (
                    false,
                    format!("from {from} to {to} by {column}, and older rows that others point at"),
                )
            }
            (Some(How::Keys { column, .. }), Some(b)) => (
                false,
                format!(
                    "from {column} {} (about {}), and older rows that others point at",
                    b.3 + 1,
                    self.want.from - Days::new(plan::BEFORE)
                ),
            ),
            (Some(How::LinesOf { link }), _) => (
                false,
                format!(
                    "lines of the rows of {}",
                    up(&self.h, &link.to_table).unwrap_or_default()
                ),
            ),
            (_, Some(b)) if p.short.is_some() => (false, format!("from {} {}", b.0, b.3 + 1)),
            _ => (true, "all rows".into()),
        };
        all &= p.short.is_none();
        let p = &mut self.h.tables[i];
        (p.all, p.which) = (all, which);
    }
    /// The main rows of a table are here: its indexes, so that it can be searched.
    fn finish(&mut self, i: usize) -> Result<()> {
        self.h.tables[i].done = true;
        let t = self.info(i);
        let here: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
        let tx = self.c.unchecked_transaction().map_err(lost)?;
        lite::ways(&tx, &t, &here).map_err(lost)?;
        // servers do not always say how lines find their header
        for (n, l) in self.h.links.iter().enumerate() {
            for (name, on) in [
                (&l.to_table, &l.to_columns),
                (&l.from_table, &l.from_columns),
            ] {
                if *name == t.name && !on.first().is_none_or(|c| plan::leads(&t, c)) {
                    let on: Vec<String> = on.iter().map(|c| quote(c)).collect();
                    let own = quote(&format!("link {n} {}", t.name));
                    tx.execute_batch(&format!(
                        "CREATE INDEX IF NOT EXISTS {own} ON {} ({})",
                        quote(&t.table),
                        on.join(", ")
                    ))
                    .map_err(lost)?;
                }
            }
        }
        Self::save(&tx, i, &self.h.tables[i]).map_err(lost)?;
        tx.commit().map_err(lost)
    }
    fn short(&mut self, i: usize, why: String) {
        self.h.tables[i].short.get_or_insert(why);
    }
    fn room(&mut self, rows: u64) {
        let left = self.want.bytes.saturating_sub(self.used()).max(1 << 20);
        let l = self.s.limits();
        (l.rows, l.bytes) = (rows.max(1) as usize, left.min(512 << 20) as usize);
        l.seconds = self.want.seconds.max(1);
    }
    fn full(&mut self, i: usize) -> bool {
        let gb = self.want.bytes as f64 / (1u64 << 30) as f64;
        let full = self.used() >= self.want.bytes;
        if full {
            self.short(i, format!("the limit of {gb} GB was reached"));
        }
        full
    }
    fn own(&mut self, i: usize, how: How) -> Result<()> {
        let t = self.info(i);
        if self.h.tables[i].by.is_none() {
            self.h.tables[i].by = self.pieces(&t, &how)?;
            let rows = t.rows.unwrap_or(0).max(1) as i128;
            if let Some((_, _, a, z)) = &self.h.tables[i].by {
                let wide = (*z as i128 - *a as i128 + 1) * (PAGE as i128 * 2 / 3) / rows;
                self.h.tables[i].wide = wide.clamp(1, i64::MAX as i128 / 4) as i64;
            }
        }
        if self.h.tables[i].by.is_some() {
            self.in_pieces(i, &t)?;
        } else {
            // no way to divide it: one question
            self.say(format!("reading {}", t.name))?;
            self.room(self.want.rows);
            let filter = match &how {
                How::Days { column, from, to } => plan::days(&t, column, *from, *to),
                _ => Filter::All,
            };
            if !self.full(i) {
                let r = self.s.read(&Read {
                    filter,
                    ..Read::all(&t.name)
                });
                match r {
                    Ok(r) => {
                        if r.cut.is_some() {
                            let n = plan::count(r.table.rows as u64);
                            self.short(i, format!("only {n} rows, whichever came first, because of the limit; no index divides it"));
                        }
                        self.add(i, r, |_| true)?;
                    }
                    Err(e) if stops(&e) => return Err(e),
                    Err(Error::Timeout(_)) => {
                        let s = self.want.seconds;
                        self.short(i, format!("nothing came: it took more than {s} seconds, and no index divides it (--seconds allows more)"));
                    }
                    Err(e) => self.short(i, format!("nothing came: {e}")),
                }
            }
        }
        self.finish(i)
    }
    /// By what a table is read in pieces, and from where to where.
    fn pieces(&mut self, t: &TableInfo, how: &How) -> Result<Option<(String, bool, i64, i64)>> {
        Ok(match how {
            How::Days { column, from, to } if plan::leads(t, column) => {
                Some((column.clone(), true, number(*from), number(*to)))
            }
            How::Keys { column, from, to } => Some((column.clone(), false, *from, *to)),
            How::Whole if t.rows.is_none_or(|n| n > PAGE as u64 / 2) => {
                let Some(k) = step_by(t) else { return Ok(None) };
                let mut ends = vec![];
                for newest in [false, true] {
                    let some = Some(k.clone());
                    let r = self.s.read(&Read {
                        table: t.name.clone(),
                        columns: vec![k.clone()],
                        limit: Some(1),
                        newest_by: some.clone().filter(|_| newest),
                        first_by: some.filter(|_| !newest),
                        ..Read::default()
                    });
                    match r {
                        Ok(r) => match r.table.columns.first().and_then(|c| c.cells.first()) {
                            Some(Value::Int(n)) => ends.push(*n),
                            _ => return Ok(None),
                        },
                        Err(e) if stops(&e) => return Err(e),
                        Err(_) => return Ok(None),
                    }
                }
                Some((k, false, ends[0], ends[1]))
            }
            _ => None,
        })
    }
    /// Newest first, so that a limit leaves the latest rows without a hole.
    fn in_pieces(&mut self, i: usize, t: &TableInfo) -> Result<()> {
        let mut most = PAGE as u64;
        loop {
            let p = &self.h.tables[i];
            let (column, date, first, last) = p.by.clone().unwrap();
            let (wide, p_rows) = (p.wide.max(1), p.rows);
            if last < first {
                return Ok(());
            }
            if p.rows >= self.want.rows {
                let n = plan::count(self.want.rows);
                self.short(
                    i,
                    format!("only the newest rows, because of the limit of {n} rows for a table"),
                );
                return Ok(());
            }
            if self.full(i) {
                return Ok(());
            }
            let from = last.saturating_sub(wide - 1).max(first);
            let what = if date {
                day(last).to_string()
            } else {
                format!("{column} {last}")
            };
            self.say(format!("reading {} back from {what}", t.name))?;
            let still = self.want.rows - p_rows;
            self.room(most.min(still));
            let filter = match date {
                true => plan::days(t, &column, day(from), day(last)),
                false => Filter::Range {
                    column: column.clone(),
                    from: Value::Int(from),
                    to: Value::Int(last),
                },
            };
            match self.s.read(&Read {
                filter,
                ..Read::all(&t.name)
            }) {
                Ok(r) if r.cut.is_some() => {
                    if from < last {
                        self.h.tables[i].wide = (wide / 3).max(1);
                    } else if most < still {
                        // one key or one day has more
                        most = still;
                    } else {
                        self.short(
                            i,
                            format!("only the newest rows, up to {what}: the next ones would pass the limit of {} rows for a table", plan::count(self.want.rows)),
                        );
                        return Ok(());
                    }
                }
                Ok(r) => {
                    let n = r.table.rows;
                    most = PAGE as u64;
                    let p = &mut self.h.tables[i];
                    p.by = Some((column, date, first, from - 1));
                    p.wide = match n {
                        0 => wide.saturating_mul(16),
                        n if n < PAGE / 3 => wide.saturating_mul(2),
                        _ => wide,
                    }
                    .min(i64::MAX / 4);
                    self.add(i, r, |_| true)?;
                }
                Err(e) if stops(&e) => return Err(e),
                Err(Error::Timeout(_)) if from < last => self.h.tables[i].wide = (wide / 4).max(1),
                Err(e) => {
                    self.short(i, format!("only the rows after {what}: {e}"));
                    return Ok(());
                }
            }
        }
    }
    /// Rows and the place where the work stands, in one stroke.
    fn add(&mut self, i: usize, r: Rows, keep: impl Fn(usize) -> bool) -> Result<u64> {
        let tx = self.c.unchecked_transaction().map_err(lost)?;
        let p = &mut self.h.tables[i];
        let n = lite::put(&tx, &p.table, &r.table, &Forms::default(), keep).map_err(lost)?;
        p.rows += n;
        p.bytes += r.bytes as u64 * n / r.table.rows.max(1) as u64;
        Self::save(&tx, i, p).map_err(lost)?;
        tx.commit().map_err(lost)?;
        Ok(n)
    }
    fn find(&self, name: &str) -> Option<usize> {
        self.h.tables.iter().position(|p| p.name == name && p.done)
    }
    /// Lines of the headers that came since the last time. Returns how many headers those were.
    fn lines(&mut self, i: usize, link: &Link) -> Result<usize> {
        let Some(up) = self.find(&link.to_table) else {
            self.short(i, format!("{} is not in the copy", link.to_table));
            return Ok(0);
        };
        let head = self.info(up);
        let kinds: Vec<_> = link
            .to_columns
            .iter()
            .map(|c| head.column(c).map(|c| c.kind))
            .collect();
        let columns: Vec<String> = link.to_columns.iter().map(|c| quote(c)).collect();
        let ask = format!(
            "SELECT rowid, {} FROM {} WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
            columns.join(","),
            quote(&head.table)
        );
        let (mut done, mut some) = (0, HEADERS);
        loop {
            let from = self.h.tables[i].lines;
            // numbers that follow one another are asked for as one stretch, so more of them at once
            let single = kinds.len() == 1 && kinds[0] == Some(Kind::Int);
            let many = if single && some == HEADERS {
                HEADERS * 20
            } else {
                some
            };
            let mut last = from;
            let mut want: Vec<Vec<Value>> = vec![];
            {
                let mut q = self.c.prepare(&ask).map_err(lost)?;
                let mut rows = q.query((from, many as i64)).map_err(lost)?;
                while let Some(r) = rows.next().map_err(lost)? {
                    let mut k = vec![];
                    for (n, kind) in kinds.iter().enumerate() {
                        k.push(value(r.get(n + 1).map_err(lost)?, *kind));
                    }
                    if want.len() >= some && !stretch(&want, &k) {
                        break;
                    }
                    last = r.get(0).map_err(lost)?;
                    want.push(k);
                }
            }
            if last == from {
                return Ok(done);
            }
            if self.full(i) || self.h.tables[i].short.is_some() {
                return Ok(done);
            }
            if self.h.tables[i].rows >= self.want.rows {
                let n = plan::count(self.want.rows);
                self.short(i, format!("lines of the newest headers only, because of the limit of {n} rows for a table"));
                return Ok(done);
            }
            let name = self.h.tables[i].name.clone();
            self.say(format!("reading {name}, lines of {} rows", want.len()))?;
            let n = want.len();
            match self.fetch(i, &link.from_columns, &want) {
                Ok(Some((r, keep))) => {
                    self.h.tables[i].lines = last;
                    self.add(i, r, |x| keep[x])?;
                    done += n;
                }
                Ok(None) => {
                    self.h.tables[i].lines = last;
                    Self::save(&self.c, i, &self.h.tables[i]).map_err(lost)?;
                }
                Err(Error::Timeout(_)) if some > 20 => some /= 4,
                Err(e) if stops(&e) => return Err(e),
                Err(e) => {
                    self.short(i, format!("not all lines: {e}"));
                    return Ok(done);
                }
            }
        }
    }
    /// The rows whose columns hold one of these keys, and which of the rows that came are meant.
    fn fetch(
        &mut self,
        i: usize,
        columns: &[String],
        want: &[Vec<Value>],
    ) -> Result<Option<(Rows, Vec<bool>)>> {
        let mut parts = vec![];
        for (n, c) in columns.iter().enumerate() {
            let values = plan::distinct(want.iter().map(|k| k[n].clone()).collect());
            if values.is_empty() {
                return Ok(None);
            }
            let whole: Option<Vec<i64>> = (values.iter())
                .map(|v| {
                    if let Value::Int(i) = v {
                        Some(*i)
                    } else {
                        None
                    }
                })
                .collect();
            let ends = whole
                .filter(|w| w.len() > HEADERS)
                .and_then(|w| Some((*w.iter().min()?, *w.iter().max()?)));
            parts.push(match ends {
                Some((a, z)) => Filter::Range {
                    column: c.clone(),
                    from: Value::Int(a),
                    to: Value::Int(z),
                },
                None => Filter::In {
                    column: c.clone(),
                    values,
                },
            });
        }
        let name = self.h.tables[i].name.clone();
        self.room(self.want.rows.max(PAGE as u64));
        let r = self.s.read(&Read {
            filter: Filter::And(parts),
            ..Read::all(name)
        })?;
        if r.cut.is_some() {
            return Err(Error::Timeout("more rows than allowed".into()));
        }
        let keys: HashSet<Vec<String>> = want
            .iter()
            .filter_map(|k| k.iter().map(plan::spell).collect())
            .collect();
        let keep = plan::tuples(&r.table, columns)
            .iter()
            .map(|k| k.as_ref().is_some_and(|k| keys.contains(k)))
            .collect();
        Ok(Some((r, keep)))
    }
    /// Older rows that copied rows point at.
    fn up(&mut self) -> Result<usize> {
        let mut found = 0;
        for n in 0..self.h.links.len() {
            let l = self.h.links[n].clone();
            let (Some(a), Some(b)) = (self.find(&l.from_table), self.find(&l.to_table)) else {
                continue;
            };
            // a table copied whole points at all years: only the rows of the window pull others in
            let cut = |i: usize| self.h.tables[i].how != Some(How::Whole);
            if !cut(a) || !cut(b) {
                continue;
            }
            let (line, head) = (self.info(a), self.info(b));
            let on: Vec<(String, String)> = (l.from_columns.iter().zip(&l.to_columns))
                .map(|(x, y)| (quote(x), quote(y)))
                .collect();
            let all = |f: &dyn Fn(&(String, String)) -> String, with: &str| {
                on.iter().map(f).collect::<Vec<_>>().join(with)
            };
            let (x, y) = (quote(&line.table), quote(&head.table));
            let last: i64 = self
                .c
                .query_row(
                    &format!("SELECT COALESCE(max(rowid), 0) FROM {x}"),
                    [],
                    |r| r.get(0),
                )
                .map_err(lost)?;
            let sql = format!(
                "SELECT DISTINCT {} FROM {x} a WHERE a.rowid > ?1 AND {} AND NOT EXISTS (SELECT 1 FROM {y} b WHERE {})",
                all(&|c| format!("a.{}", c.0), ","),
                all(&|c| format!("a.{} IS NOT NULL", c.0), " AND "),
                all(&|c| format!("b.{} = a.{}", c.1, c.0), " AND "),
            );
            let kinds: Vec<_> = l
                .from_columns
                .iter()
                .map(|c| line.column(c).map(|c| c.kind))
                .collect();
            let keys = {
                let mut q = self.c.prepare(&sql).map_err(lost)?;
                let got = q.query_map([self.h.looked[n]], |r| {
                    kinds
                        .iter()
                        .enumerate()
                        .map(|(i, k)| r.get(i).map(|v: Lite| value(v, *k)))
                        .collect()
                });
                let got: rusqlite::Result<Vec<Vec<Value>>> = got.map_err(lost)?.collect();
                got.map_err(lost)?
            };
            let way = l.to_columns.iter().any(|c| plan::leads(&head, c));
            if !way && keys.len() > HEADERS && self.s.dialect != Dialect::Sqlite {
                self.short(b, "older rows that others point at are missing: there is no index to find them by".into());
                continue;
            }
            for some in keys.chunks(HEADERS) {
                self.say(format!(
                    "reading older rows of {} that others point at",
                    head.name
                ))?;
                let (r, keep) = match self.fetch(b, &l.to_columns, some) {
                    Ok(Some(r)) => r,
                    Ok(None) => continue,
                    Err(e) if stops(&e) => return Err(e),
                    Err(e) => {
                        self.short(
                            b,
                            format!("older rows that others point at are missing: {e}"),
                        );
                        break;
                    }
                };
                // the same code in other letters may have brought it before
                let mut keep = keep;
                {
                    let same = all(&|c| format!("{} = ?", c.1), " AND ");
                    let there = format!("SELECT 1 FROM {y} WHERE {same}");
                    let mut there = self.c.prepare(&there).map_err(lost)?;
                    let place = |c: &String| {
                        let same = |x: &model::Column| x.name.eq_ignore_ascii_case(c);
                        r.table.columns.iter().position(same)
                    };
                    let place: Vec<usize> = l.to_columns.iter().filter_map(place).collect();
                    for row in (0..keep.len()).filter(|row| keep[*row]).collect::<Vec<_>>() {
                        let cell = |c: &usize| lite::cell(&r.table.columns[*c].cells[row], false);
                        let k = rusqlite::params_from_iter(place.iter().map(cell));
                        keep[row] = !there.exists(k).map_err(lost)?;
                    }
                }
                found += self.add(b, r, |x| keep[x])? as usize;
            }
            self.h.looked[n] = last;
            store(&self.c, &self.h).map_err(lost)?;
        }
        Ok(found)
    }
}
/// Whether numbers so far and this one lie close enough together to be read from the first to the last.
fn stretch(keys: &[Vec<Value>], next: &[Value]) -> bool {
    let n = |k: &[Value]| {
        if let Some(Value::Int(i)) = k.first() {
            Some(*i)
        } else {
            None
        }
    };
    match (n(&keys[0]), n(next)) {
        (Some(a), Some(z)) => a.abs_diff(z) < 3 * keys.len() as u64,
        _ => false,
    }
}
/// What the copy holds, for people and for whoever writes the definitions.
pub fn told(h: &Held) -> String {
    let mut o = format!(
        "A copy of {}, read from {} UTC on.\n",
        h.of,
        h.begun.format("%Y-%m-%d %H:%M")
    );
    let rows: u64 = h.tables.iter().map(|p| p.rows).sum();
    o += &format!(
        "{} tables, {} rows. In the copy the tables have no schema in front of their name.\n",
        h.tables.len(),
        plan::count(rows)
    );
    let mut list = |title: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            o += &format!("\n{title}\n");
            for l in lines {
                o += &format!("  {l}\n");
            }
        }
    };
    let row = |p: &Part| format!("{} {} rows", p.table, plan::count(p.rows));
    list(
        "NOT COMPLETE. A report that reads these can miss rows:",
        h.tables
            .iter()
            .filter_map(|p| Some(format!("{}, {}: {}", row(p), p.which, p.short.as_ref()?)))
            .collect(),
    );
    list(
        "Not copied:",
        h.left.iter().map(|(t, w)| format!("{t}: {w}")).collect(),
    );
    list("Never read, because they hold passwords:", h.secret.clone());
    list("Left out as you said:", h.leave.clone());
    list(
        "The latest rows only:",
        h.tables
            .iter()
            .filter(|p| !p.all && p.short.is_none())
            .map(|p| format!("{}, {}", row(p), p.which))
            .collect(),
    );
    list(
        "Whole:",
        h.tables.iter().filter(|p| p.all).map(row).collect(),
    );
    o
}
/// Days before `today` for so many months.
pub fn months_back(today: NaiveDate, months: u32) -> NaiveDate {
    today
        .checked_sub_months(chrono::Months::new(months))
        .unwrap_or(today - Days::new(730))
}
