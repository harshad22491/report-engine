//! One company: its folder, its store, its database, its workbooks, and the search for the rules.
use super::logs::{tidy, Log};
use super::mirror::{self, Note, Quiet};
use super::sqlite::Sqlite;
use super::{auth, secret};
use crate::desk::doubt::{Found, Proven};
use crate::desk::local::fill_book;
use crate::desk::store::{Op, Store};
use crate::desk::*;
use chrono::{Datelike, Local as Clock, NaiveDate, Utc};
use model::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const BACKUPS: usize = 30;
const BIGGEST_BOOK: usize = 100 << 20;

pub struct Office {
    pub data: PathBuf,
    pub id: String,
    pub desk: Mutex<Desk<Sqlite>>,
    pub side: Mutex<DataSide>,
    pub guard: Mutex<auth::Guard>,
    pub job: Mutex<Job>,
    pub log: Log,
    /// Held as long as the app runs: one app per company folder.
    _lock: std::fs::File,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct Job {
    pub running: bool,
    pub finished: bool,
    pub error: Option<String>,
    pub steps: Vec<Step>,
    /// How far the step at work is, 0 to 1, when that is known.
    pub part: Option<f32>,
    /// How far it will be when the list it is at is done.
    pub next: Option<f32>,
    pub seconds: u64,
    #[serde(skip)]
    since: Option<Instant>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Step {
    pub label: String,
    pub state: &'static str,
    pub detail: Option<String>,
}
impl Job {
    fn next(&mut self, detail: Option<String>) {
        self.part = None;
        if let Some(s) = self.steps.iter_mut().find(|s| s.state == "run") {
            s.state = "done";
            if detail.is_some() {
                s.detail = detail;
            }
        }
        if let Some(s) = self.steps.iter_mut().find(|s| s.state == "wait") {
            s.state = "run";
        }
    }
    fn say(&mut self, detail: String) {
        if let Some(s) = self.steps.iter_mut().find(|s| s.state == "run") {
            s.detail = Some(detail);
        }
    }
}
/// "MySQL 8.0.36 ...": from 8.0.14 the newer way of writing works. MariaDB and older ones get the older way.
fn new_mysql(about: &str) -> bool {
    let Some(v) = about.split("MySQL ").nth(1) else {
        return false;
    };
    let mut n = v
        .split(|c: char| !c.is_ascii_digit())
        .map(|x| x.parse::<u32>().unwrap_or(0));
    let mut next = || n.next().unwrap_or(0);
    (next(), next(), next()) >= (8, 0, 14)
}
/// Where the data is. The password is not here.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceDoc {
    pub kind: String,
    pub place: String,
    /// Of Tally, whose company is `database`: read from this day on, when not from the beginning.
    pub from: String,
    pub server: String,
    pub port: String,
    pub database: String,
    pub user: String,
    /// Accept the server's own certificate.
    pub trust: bool,
    /// Sign in as the Windows user.
    pub windows: bool,
    pub has_password: bool,
    pub about: Option<String>,
    pub warning: Option<String>,
    /// How the connection is encrypted, when that is not as it should be.
    pub notice: Option<String>,
    pub ready: bool,
}
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct SourceForm {
    #[serde(flatten)]
    doc: SourceDoc,
    password: String,
}

/// The data side of the desk. The daily rows come from one SELECT; the search and tried-out rules
/// work on a copy in memory.
#[derive(Default)]
pub struct DataSide {
    pub data: PathBuf,
    pub id: String,
    pub source: SourceDoc,
    open: Option<Box<dyn source::Source>>,
    /// The copy in memory, when it was used last, and when it was read.
    copy: Option<(Arc<Database>, Instant, Instant)>,
    regions: Option<BTreeMap<String, Arc<Region>>>,
    queries: BTreeMap<String, String>,
    /// The copy on disk of a server, for SELECTs written in SQLite.
    mirror: Option<(Box<dyn source::Source>, Note)>,
    /// Somebody asked for the next copy to be read whole.
    all_again: bool,
    pub quiet: Option<Quiet>,
    /// Of a folder of exports: the newest file, and what all of them add up to.
    seen: Option<Seen>,
    /// The last try to renew it went wrong; not tried again at every click.
    failed: Option<(Instant, String)>,
}
type Seen = (std::time::SystemTime, u64, usize);
/// When a file of a folder was written last. Nothing in the folder can be newer than that.
fn newest(dir: &Path) -> Option<Seen> {
    let all = std::fs::read_dir(dir).ok()?.flatten();
    let files = all
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file());
    files.fold(None, |s: Option<Seen>, m| {
        let at = m.modified().ok()?;
        let (t, size, n) = s.unwrap_or((at, 0, 0));
        Some((t.max(at), size + m.len(), n + 1))
    })
}
/// Which database this is, so that a copy of another one is never taken for it.
fn of(s: &SourceDoc) -> String {
    match s.kind.as_str() {
        "tally" => json!([s.kind, s.server, s.port, s.database, s.from]),
        _ => json!([s.kind, s.server, s.port, s.database]),
    }
    .to_string()
}
/// Where Tally answers: this computer and port 9000 unless said otherwise.
fn tally_at(doc: &SourceDoc) -> Result<source::Address, String> {
    let or = |s: &str, usual: &str| match s.trim() {
        "" => usual.to_string(),
        s => s.to_string(),
    };
    let port = or(&doc.port, "9000").parse();
    let mut options = BTreeMap::new();
    if !doc.from.is_empty() {
        options.insert("from".to_string(), doc.from.clone());
    }
    Ok(source::Address {
        scheme: "tally".into(),
        host: or(&doc.server, "localhost"),
        port: Some(port.map_err(|_| "The port is a number, usually 9000.")?),
        database: doc.database.trim().into(),
        options,
        ..Default::default()
    })
}
/// While a date is still running its rows still change: a copy of it serves this long.
const TODAY_SERVES: i64 = 15;
/// Seconds before a failed copy is tried again by itself.
const AGAIN: u64 = 600;
impl DataSide {
    fn connect(
        &self,
        doc: &SourceDoc,
        password: Option<String>,
    ) -> Result<Box<dyn source::Source>, String> {
        if doc.kind == "tally" {
            // Tally itself is only asked when the copy is renewed
            let n = Note::load(&self.data).filter(|n| n.of == of(doc));
            let n = n.ok_or("Tally has not been read yet.")?;
            let place = self.data.join(&n.file);
            return source::open(&place.to_string_lossy()).map_err(|e| sentence(&e.to_string()));
        }
        let net = matches!(doc.kind.as_str(), "mssql" | "mysql" | "postgres");
        if !net {
            if doc.place.trim().is_empty() {
                return Err("Say where the file or folder is.".into());
            }
            if doc.place.contains("://") || doc.place.starts_with("odbc:") {
                return Err("Give a file or a folder on this computer.".into());
            }
            return source::open(&doc.place).map_err(|e| sentence(&e.to_string()));
        }
        if doc.server.trim().is_empty() || doc.database.trim().is_empty() {
            return Err("The server and the database are needed.".into());
        }
        let password = match password {
            Some(p) => p,
            None => secret::get(&self.id, &self.data)?.unwrap_or_default(),
        };
        let (host, instance) = match doc.server.trim().split_once('\\') {
            Some((h, i)) => (h.to_string(), Some(i.to_string())),
            None => (doc.server.trim().to_string(), None),
        };
        let port = match doc.port.trim() {
            "" => None,
            p => Some(
                p.parse()
                    .map_err(|_| "The port is a number such as 1433.")?,
            ),
        };
        let mut options = BTreeMap::new();
        if doc.trust {
            options.insert("trust".to_string(), "yes".to_string());
        }
        if doc.windows {
            options.insert("auth".to_string(), "windows".to_string());
        }
        let a = source::Address {
            scheme: doc.kind.clone(),
            user: doc.user.trim().into(),
            password,
            host,
            instance,
            port,
            database: doc.database.trim().into(),
            options,
        };
        source::open_address(&a).map_err(|e| sentence(&e.to_string()))
    }
    fn source(&mut self) -> Result<&mut Box<dyn source::Source>, String> {
        // exports that were replaced by newer ones
        if self.source.kind == "folder" {
            let now = newest(Path::new(self.source.place.trim()));
            if now != self.seen {
                (self.open, self.copy, self.seen) = (None, None, now);
            }
        }
        if self.open.is_none() {
            if !self.source.ready {
                return Err("No database is set up yet.".into());
            }
            let s = self.connect(&self.source.clone(), None)?;
            // it can have changed since the database was set up
            self.source.notice = s.notice();
            self.open = Some(s);
        }
        self.open.as_mut().ok_or_else(|| "No database.".into())
    }
    fn database(&mut self) -> Result<Arc<Database>, String> {
        if let Some((db, used, _)) = &mut self.copy {
            *used = Instant::now();
            return Ok(db.clone());
        }
        let regions: Vec<Region> = match self.on_server() {
            true => self
                .regions()?
                .values()
                .map(|r| r.as_ref().clone())
                .collect(),
            false => vec![],
        };
        let (db, _) = load(self.source()?.as_mut(), &regions, &mut |_| {})?;
        let db = Arc::new(db);
        self.copy = Some((db.clone(), Instant::now(), Instant::now()));
        Ok(db)
    }
    fn on_server(&self) -> bool {
        matches!(self.source.kind.as_str(), "mssql" | "mysql" | "postgres")
    }
    /// One date from the database as it is now.
    fn one_day(
        &mut self,
        rule: &RowRule,
        exprs: &[Expr],
        day: NaiveDate,
        when: &When,
    ) -> Result<Vec<Made>, String> {
        if self.tally() {
            self.mirror(&[], day, false, &mut |_| {})?;
        }
        if let Some(sql) = self.query(rule, exprs, when)? {
            return self.select(&sql, exprs.len(), day);
        }
        // Files on this computer can be read again as a whole.
        if self
            .copy
            .as_ref()
            .is_some_and(|c| c.2.elapsed().as_secs() > 60)
        {
            self.copy = None;
        }
        let db = self.database()?;
        crate::desk::local::rows_in_memory(&db, rule, exprs, when)
    }
    /// The SELECT for this rule. Written once, when the tables are at hand, tried on a date of the old
    /// file, and kept in the company's folder. None: it gave other rows than the rule does.
    fn query(
        &mut self,
        rule: &RowRule,
        exprs: &[Expr],
        when: &When,
    ) -> Result<Option<String>, String> {
        let path = self.data.join("queries.json");
        if self.queries.is_empty() {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            self.queries = serde_json::from_str(&text).unwrap_or_default();
        }
        let off: Vec<String> = when.days_off.iter().map(ToString::to_string).collect();
        let dialect = self.source()?.dialect();
        let about = json!([
            env!("CARGO_PKG_VERSION"),
            format!("{dialect:?}"),
            rule,
            exprs,
            off
        ])
        .to_string();
        let key = auth::hex(&<sha2::Sha256 as sha2::Digest>::digest(about.as_bytes()));
        if let Some(q) = self.queries.get(&key) {
            return self.usable(q.clone());
        }
        let db = self.database()?;
        let fields: Vec<(String, Expr)> = exprs
            .iter()
            .enumerate()
            .map(|(i, e)| (format!("c{i}"), e.clone()))
            .collect();
        let opts = sql::Opts {
            weekly_off: when.days_off.clone(),
            holidays: vec![],
            report_date: true,
            // The data may change tomorrow: rely only on what the rule itself says.
            trust_data: false,
            case_sensitive: false,
        };
        let dialect = match dialect {
            source::Dialect::Sqlite => sql::Dialect::Sqlite,
            source::Dialect::SqlServer => sql::Dialect::SqlServer,
            source::Dialect::Postgres => sql::Dialect::Postgres,
            source::Dialect::MySql if new_mysql(&self.source()?.describe()) => sql::Dialect::MySql8,
            source::Dialect::MySql => sql::Dialect::MySql57,
        };
        let q = sql::select(&db, rule, &fields, dialect, &opts)?;
        // The remarks on top are for people; the guard lets nothing through but the SELECT.
        let q: String = q
            .sql
            .lines()
            .skip_while(|l| l.starts_with("--"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut right = true;
        if let Some(day) = when.known {
            let one = When {
                dates: vec![day],
                ..when.clone()
            };
            let rule_says = crate::desk::local::rows_in_memory(&db, rule, exprs, &one)?;
            right = match self.select(&q, exprs.len(), day) {
                Ok(got) => same_rows(&got, &rule_says),
                Err(e) => return Err(e),
            };
        }
        let q = if right { q } else { String::new() };
        self.queries.insert(key, q.clone());
        let _ = std::fs::write(&path, json!(self.queries).to_string());
        self.usable(q)
    }
    fn usable(&self, q: String) -> Result<Option<String>, String> {
        match q.is_empty() {
            false => Ok(Some(q)),
            true if self.on_server() => Err("The question to the database gave other rows than the rule on a date of the old file, so it is not used. Please tell the maker of this app.".into()),
            true => Ok(None),
        }
    }
    fn of(&self) -> String {
        of(&self.source)
    }
    fn tally(&self) -> bool {
        self.source.kind == "tally"
    }
    fn needs_copy(&self, sql: &WrittenSql) -> bool {
        (self.on_server() || self.tally()) && sql.dialect == "sqlite"
    }
    fn quiet_now(&self) -> Result<(), String> {
        match self
            .quiet
            .filter(|q| (self.on_server() || self.tally()) && q.holds(Clock::now().time()))
        {
            Some(q) => Err(q.say()),
            None => Ok(()),
        }
    }
    fn open_mirror(&mut self) {
        if self.mirror.is_none() {
            let note = Note::load(&self.data).filter(|n| n.of == self.of());
            self.mirror = note.and_then(|n| {
                let s = source::open(&self.data.join(&n.file).to_string_lossy()).ok()?;
                Some((s, n))
            });
        }
    }
    /// The copy, made or renewed when it cannot hold all of date `need`. `fresh`: renewed in any case.
    fn mirror(
        &mut self,
        more: &[WrittenSql],
        need: NaiveDate,
        fresh: bool,
        say: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        self.open_mirror();
        let old = self.mirror.as_ref().map(|m| m.1.clone());
        // of Tally everything is there
        let tally = self.tally();
        let known = |n: &Note| tally || more.iter().all(|q| n.queries.contains(&q.text));
        let today = Clock::now().date_naive();
        let serves = |n: &Note| {
            let age = (Utc::now() - n.at).num_minutes();
            known(n) && (n.day > need || need >= today && n.day == today && age < TODAY_SERVES)
        };
        if !fresh && old.as_ref().is_some_and(serves) {
            return Ok(());
        }
        let tried = self
            .failed
            .as_ref()
            .filter(|f| !fresh && f.0.elapsed().as_secs() < AGAIN);
        let new = match tried {
            Some(f) => Err(f.1.clone()),
            None => self.quiet_now().and_then(|_| {
                let r = self.make_mirror(old.as_ref(), more, say);
                self.failed = r.as_ref().err().map(|e| (Instant::now(), e.clone()));
                r
            }),
        };
        match (new, old) {
            (Ok(()), _) => Ok(()),
            (Err(e), _) if fresh => Err(e),
            // It has a part of this date at least; who asks is told when it was made.
            (Err(_), Some(n)) if known(&n) && n.day >= need => Ok(()),
            (Err(e), Some(n)) if known(&n) => Err(format!(
                "The copy of the database was made on {}, so it cannot have all of this date. A new one could not be made: {e}",
                n.day.format("%d/%m/%Y")
            )),
            (Err(e), _) => Err(e),
        }
    }
    fn make_mirror(
        &mut self,
        old: Option<&Note>,
        more: &[WrittenSql],
        say: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        if self.tally() {
            return self.read_tally(old, say);
        }
        let mut queries = old.map_or(vec![], |n| n.queries.clone());
        let mut gives = old.map_or(vec![], |n| n.gives.clone());
        for q in more {
            if !queries.contains(&q.text) {
                queries.push(q.text.clone());
            }
            gives.extend(q.columns.iter().map(|c| c.1.clone()));
        }
        gives.sort();
        gives.dedup();
        let regions: Vec<Region> = self
            .regions()?
            .values()
            .map(|r| r.as_ref().clone())
            .collect();
        let all = std::mem::take(&mut self.all_again);
        let last = old.filter(|n| {
            !all && n.queries == queries && (Utc::now() - n.whole).num_days() < mirror::WHOLE_AFTER
        });
        let note = Note {
            at: Utc::now(),
            day: Clock::now().date_naive(),
            of: self.of(),
            queries,
            gives,
            ..Note::default()
        };
        let dir = self.data.clone();
        // A connection left open overnight may be gone: begin with a new one.
        self.open = None;
        let s = self.source()?;
        let part = match last {
            Some(n) => mirror::renew(s.as_mut(), &dir, n, note.clone(), say),
            None => Ok(None),
        };
        let made = match part {
            Ok(None) => mirror::make(s.as_mut(), &dir, &regions, note, say),
            r => r.map(|n| n.unwrap_or_default()),
        };
        if made.is_err() {
            mirror::tidy(&dir, old.map(|n| n.file.as_str()));
        }
        // Nothing keeps a connection to the server between two copies.
        self.open = None;
        made?;
        self.mirror = None;
        self.open_mirror();
        match self.mirror {
            Some(_) => Ok(()),
            None => Err("The new copy of the database cannot be opened.".into()),
        }
    }
    fn read_tally(
        &mut self,
        old: Option<&Note>,
        say: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        let at = tally_at(&self.source)?;
        let note = Note {
            at: Utc::now(),
            day: Clock::now().date_naive(),
            of: self.of(),
            ..Note::default()
        };
        let anew = std::mem::take(&mut self.all_again);
        let made = mirror::of_tally(&at, &self.data, old, note, anew, say);
        if made.is_err() {
            mirror::tidy(&self.data, old.map(|n| n.file.as_str()));
        }
        made?;
        (self.mirror, self.open, self.copy) = (None, None, None);
        self.open_mirror();
        match self.mirror {
            Some(_) => Ok(()),
            None => Err("The new copy of the books cannot be opened.".into()),
        }
    }
    fn ask(
        &mut self,
        copy: bool,
        query: &str,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Table, source::Error> {
        let gone = |s: String| source::Error::Refused(s);
        if copy {
            let m = self
                .mirror
                .as_mut()
                .ok_or_else(|| gone("There is no copy of the database.".into()))?;
            let got = m.0.select(query, from, to)?;
            return match got.cut {
                Some(cap) => Err(gone(format!("the SELECT gave too much ({cap})"))),
                None => Ok(got.table),
            };
        }
        let mut got = self.source().map_err(gone)?.select(query, from, to);
        if matches!(
            got,
            Err(source::Error::Database(_) | source::Error::Open(_))
        ) {
            // A connection left open overnight may be gone: try once with a new one.
            self.open = None;
            got = self.source().map_err(gone)?.select(query, from, to);
        }
        let got = got?;
        match got.cut {
            Some(cap) => Err(gone(format!(
                "the database gave too much ({cap}), and nothing is shown rather than a part"
            ))),
            None => Ok(got.table),
        }
    }
    fn select(&mut self, query: &str, width: usize, day: NaiveDate) -> Result<Vec<Made>, String> {
        let t = self
            .ask(false, query, day, day)
            .map_err(|e| sentence(&e.to_string()))?;
        if t.columns.len() != width + 1 {
            return Err("The database answered with other columns than asked.".into());
        }
        let mut columns: Vec<_> = t.columns.into_iter().map(|c| c.cells.into_iter()).collect();
        Ok((0..t.rows)
            .map(|_| {
                let mut cells = columns.iter_mut().map(|c| c.next().unwrap_or_default());
                cells.next();
                Made {
                    day: Some(day),
                    cells: cells.collect(),
                }
            })
            .collect())
    }
    /// Forget everything that can be read again.
    pub fn rest_now(&mut self) {
        (self.open, self.copy, self.queries) = Default::default();
    }
    /// The copy in memory goes after a while without use.
    pub fn rest(&mut self) {
        if self
            .copy
            .as_ref()
            .is_some_and(|c| c.1.elapsed().as_secs() > 900)
        {
            self.copy = None;
        }
    }
    fn books_dir(&self) -> PathBuf {
        self.data.join("books")
    }
    fn regions(&mut self) -> Result<&BTreeMap<String, Arc<Region>>, String> {
        if self.regions.is_none() {
            let (r, _) = read_books(&self.books_dir())?;
            self.regions = Some(r.into_iter().map(|r| (r.id.clone(), Arc::new(r))).collect());
        }
        Ok(self.regions.as_ref().unwrap_or(const { &BTreeMap::new() }))
    }
}
/// The rows a search needs. A small file comes whole; of a server only the part the workbooks are about.
fn load(
    s: &mut dyn source::Source,
    regions: &[Region],
    say: &mut dyn FnMut(String),
) -> Result<(Database, Vec<String>), String> {
    let wrong = |e: source::Error| sentence(&e.to_string());
    if regions.is_empty() {
        return Ok((
            s.load_all(&source::Limits::default()).map_err(wrong)?,
            vec![],
        ));
    }
    let mut tell = |p: &source::plan::Progress| {
        let left = p
            .left
            .filter(|x| *x > 5.0)
            .map_or(String::new(), |x| format!(", about {x:.0} s to go"));
        say(format!("{} of {} tables: {}{left}", p.done, p.of, p.doing));
        true
    };
    let cat = s.catalog().map_err(wrong)?;
    let hints = source::plan::Hints::from_regions(regions);
    let plan = source::plan::plan_copy(s, &cat, &hints, &mut tell).map_err(wrong)?;
    let got = source::plan::copy(s, &cat, &plan, &[], &mut tell).map_err(wrong)?;
    let left = plan.skipped.into_iter().chain(got.left);
    Ok((
        got.database,
        left.map(|(t, why)| format!("{t} ({why})")).collect(),
    ))
}
/// Every table of a file, packed for the search as it comes.
fn pack(s: &mut dyn source::Source, say: &dyn Fn(String)) -> Result<find::Store, String> {
    let wrong = |e: source::Error| sentence(&e.to_string());
    *s.limits() = source::Limits::default();
    let cat = s.catalog().map_err(wrong)?;
    let mut store = find::Store::new(cat.links.clone());
    let tables: Vec<_> = cat.tables.iter().filter(|t| !t.view).collect();
    for (i, t) in tables.iter().enumerate() {
        say(format!("{} of {} tables: {}", i, tables.len(), t.name));
        store.add(s.read(&source::Read::all(&t.name)).map_err(wrong)?.table);
    }
    Ok(store)
}
/// The same rows, in any order.
fn same_rows(a: &[Made], b: &[Made]) -> bool {
    let list = |x: &[Made]| {
        let mut v: Vec<String> = x
            .iter()
            .map(|m| m.cells.iter().map(plain).collect::<Vec<_>>().join("\u{1}"))
            .collect();
        v.sort_unstable();
        v
    };
    list(a) == list(b)
}
fn plain(v: &Value) -> String {
    match v {
        _ if v.is_blank() => String::new(),
        Value::Bool(b) => format!("{:.4}", *b as u8 as f64),
        Value::Int(_) | Value::Num(_) => format!("{:.4}", v.as_f64().unwrap_or_default() + 0.0),
        Value::DateTime(t) if t.time() == chrono::NaiveTime::MIN => t.date().to_string(),
        Value::DateTime(t) => t.to_string(),
        Value::Date(d) => d.to_string(),
        Value::Text(t) => t.trim_end().to_string(),
        Value::Null => String::new(),
    }
}
fn read_books(dir: &Path) -> Result<(Vec<Region>, Vec<String>), String> {
    let mut books = vec![];
    let mut notes = vec![];
    for name in book_names(dir) {
        let bytes = std::fs::read(dir.join(&name)).map_err(|e| format!("{name}: {}", e.kind()))?;
        let b = book::read(&name, &bytes);
        if let Some(p) = &b.problem {
            notes.push(format!("{name}: {p}"));
        }
        books.push(b);
    }
    Ok((book::regions(&books), notes))
}
fn book_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_book(n))
        .collect();
    names.sort();
    names
}
fn is_book(n: &str) -> bool {
    let n = n.to_lowercase();
    [".xlsx", ".xlsm", ".xls", ".xlsb"]
        .iter()
        .any(|e| n.ends_with(e))
}
/// `could not open: x` -> `Could not open: x.`
pub fn sentence(s: &str) -> String {
    let mut c = s.trim().trim_end_matches('.').chars();
    let first = c
        .next()
        .map(|x| x.to_uppercase().to_string())
        .unwrap_or_default();
    format!("{first}{}.", c.as_str())
}

impl Engine for DataSide {
    fn rows(&mut self, rule: &RowRule, exprs: &[Expr], when: &When) -> Result<Vec<Made>, String> {
        // Daily work: one date, one SELECT. Trying a rule on the old file: the copy in memory.
        if let [day] = when.dates[..] {
            return self.one_day(rule, exprs, day, when);
        }
        let db = self.database()?;
        crate::desk::local::rows_in_memory(&db, rule, exprs, when)
    }
    fn written(
        &mut self,
        sql: &WrittenSql,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<Made>, String> {
        let copy = self.needs_copy(sql);
        if copy {
            self.mirror(std::slice::from_ref(sql), to, false, &mut |_| {})?;
        } else {
            let speaks = match self.source()?.dialect() {
                source::Dialect::Sqlite => "sqlite",
                source::Dialect::SqlServer => "sqlserver",
                source::Dialect::Postgres => "postgres",
                source::Dialect::MySql => "mysql",
            };
            if sql.dialect != speaks {
                return Err(format!("The SELECT was written for another kind of database ({}), and this one is {speaks}. Prove the definitions on this database, or in SQLite on a copy of it.", sql.dialect));
            }
        }
        match self.ask(copy, &sql.text, from, to) {
            Ok(t) => written::made(sql, &t),
            // Too much for one go: month by month.
            Err(source::Error::Timeout(_)) if (to - from).num_days() > 31 => {
                let (mut all, mut a) = (vec![], from);
                while a <= to {
                    let next = a.with_day(1).unwrap_or(a) + chrono::Months::new(1);
                    let z = (next - chrono::Days::new(1)).min(to);
                    let t = self
                        .ask(copy, &sql.text, a, z)
                        .map_err(|e| sentence(&e.to_string()))?;
                    all.extend(written::made(sql, &t)?);
                    a = next;
                }
                Ok(all)
            }
            Err(e) => Err(sentence(&e.to_string())),
        }
    }
    fn copied(&mut self, sql: &WrittenSql) -> Option<Copied> {
        if self.source.kind == "folder" {
            let at = self.seen?.0;
            return Some(Copied {
                at: at.into(),
                day: chrono::DateTime::<Clock>::from(at).date_naive(),
                files: true,
            });
        }
        if !self.needs_copy(sql) {
            return None;
        }
        self.open_mirror();
        let n = &self.mirror.as_ref()?.1;
        Some(Copied {
            at: n.at,
            day: n.day,
            files: false,
        })
    }
    fn trouble(&mut self) -> Option<String> {
        self.failed.as_ref().map(|f| f.1.clone())
    }
    fn touched(&mut self, day: NaiveDate) -> Option<chrono::DateTime<Utc>> {
        self.open_mirror();
        self.mirror.as_ref()?.1.touched.get(&day).copied()
    }
    fn renew(&mut self) -> Result<(), String> {
        self.open_mirror();
        // Two people who press it one after the other need one copy.
        let new = |n: &Note| (Utc::now() - n.at).num_seconds() < 60;
        if self.mirror.as_ref().is_none_or(|m| new(&m.1)) {
            return Ok(());
        }
        self.mirror(&[], Clock::now().date_naive(), true, &mut |_| {})
    }
    fn region(&mut self, id: &str) -> Result<Arc<Region>, String> {
        self.regions()?
            .get(id)
            .cloned()
            .ok_or_else(|| "The workbook of this report is no longer here.".into())
    }
    fn fill(&mut self, id: &str, days: &[FillDay]) -> Result<Filled, NoFile> {
        let region = self.region(id)?;
        let path = self.books_dir().join(&region.workbook);
        let bytes = std::fs::read(path).map_err(|e| {
            format!(
                "The workbook {} cannot be read: {}",
                region.workbook,
                e.kind()
            )
        })?;
        fill_book(&region, &bytes, days)
    }
}

pub fn now() -> Now {
    Now {
        at: Utc::now(),
        today: Clock::now().date_naive(),
    }
}
impl Office {
    pub fn open(data: &Path) -> Result<Self, String> {
        let say = |e: std::io::Error| format!("The folder {} cannot be used: {e}", data.display());
        std::fs::create_dir_all(data.join("books")).map_err(say)?;
        std::fs::create_dir_all(data.join("backups")).map_err(say)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(data, std::fs::Permissions::from_mode(0o700));
        }
        let lock = std::fs::File::create(data.join("in-use")).map_err(say)?;
        if lock.try_lock().is_err() {
            return Err(format!(
                "The app is already running for {}.",
                data.display()
            ));
        }
        let words = |e| {
            Refusal::from(e).json()["error"]
                .as_str()
                .unwrap_or("")
                .to_string()
        };
        let store = Sqlite::open(&data.join("company.db")).map_err(words)?;
        let quiet =
            (store.doc("quiet").map_err(words)?).and_then(|j| serde_json::from_value(j).ok());
        let id = match store.meta("id").map_err(words)? {
            Some(id) => id,
            None => {
                let id = auth::hex(&auth::random::<8>().map_err(|_| "no random numbers")?);
                store.set_meta("id", &id).map_err(words)?;
                id
            }
        };
        let source: SourceDoc = store
            .doc("source")
            .map_err(words)?
            .and_then(|j| serde_json::from_value(j).ok())
            .unwrap_or_default();
        Ok(Office {
            data: data.into(),
            side: Mutex::new(DataSide {
                data: data.into(),
                id: id.clone(),
                source,
                quiet,
                ..DataSide::default()
            }),
            id,
            desk: Mutex::new(Desk::new(store)),
            guard: Mutex::default(),
            job: Mutex::default(),
            log: Log::new(data.join("logs")),
            _lock: lock,
        })
    }

    // ------------------------------------------------------------ set up
    pub fn info(&self) -> Answer<Json> {
        let mut side = held(&self.side);
        side.open_mirror();
        let copy = (side.mirror.as_ref().map(|m| &m.1))
            .map(|n| json!({"at": n.at, "tables": n.tables, "rows": n.rows, "read": n.read, "whole": n.whole, "seconds": n.seconds, "news": n.news}));
        Ok(json!({"source": side.source, "quiet": side.quiet, "copy": copy, "books": self.books()}))
    }
    /// Reads everything the definitions need from the server again, also what is older than the last weeks.
    pub fn copy_again(&self, who: &Actor) -> Answer<Json> {
        admin(who)?;
        {
            let mut side = held(&self.side);
            side.open_mirror();
            if side.mirror.is_none() {
                return Err(Refusal::Conflict(
                    "There is no copy of a database here.".into(),
                ));
            }
            side.all_again = true;
            let done = side.mirror(&[], Clock::now().date_naive(), true, &mut |_| {});
            side.all_again = false;
            done.map_err(Refusal::Conflict)?;
        }
        self.info()
    }
    /// When the server is left alone: `{from: "09:00", to: "12:00"}`, or both empty for never.
    pub fn set_quiet(&self, who: &Actor, a: &Json) -> Answer<Json> {
        admin(who)?;
        let at = |k: &str| {
            let t = a[k].as_str().unwrap_or("").trim().replace('.', ":");
            match t.is_empty() {
                true => Ok(None),
                false => chrono::NaiveTime::parse_from_str(&t, "%H:%M")
                    .map(Some)
                    .map_err(|_| {
                        Refusal::wrong(format!("“{t}” is not a time. Write it like 09:30."))
                    }),
            }
        };
        let quiet = match (at("from")?, at("to")?) {
            (None, None) => None,
            (Some(a), Some(b)) if a == b => {
                return Err(Refusal::wrong("The two times are the same."))
            }
            (Some(from), Some(to)) => Some(Quiet { from, to }),
            _ => return Err(Refusal::wrong("Give both times, or none.")),
        };
        let did = quiet.map(|q| json!({"from": q.from.format("%H:%M").to_string(), "to": q.to.format("%H:%M").to_string()}));
        held(&self.desk).store.write(vec![
            Op::Doc("quiet".into(), json!(quiet)),
            log(who, now(), "quiet", None, None, json!({ "after": did })),
        ])?;
        held(&self.side).quiet = quiet;
        self.info()
    }
    fn books(&self) -> Json {
        let dir = self.data.join("books");
        let all: Vec<_> = book_names(&dir)
            .into_iter()
            .map(|n| {
                let size = std::fs::metadata(dir.join(&n)).map_or(0, |m| m.len());
                json!({"name": n, "size": size})
            })
            .collect();
        json!(all)
    }
    pub fn set_database(&self, who: &Actor, a: &Json) -> Answer<Json> {
        admin(who)?;
        self.idle()?;
        let f: SourceForm = args(a)?;
        if f.doc.kind == "tally" {
            return self.set_tally(who, f.doc);
        }
        let side = held(&self.side);
        let mut doc = f.doc;
        let same_login = doc.kind == side.source.kind
            && doc.server == side.source.server
            && doc.user == side.source.user;
        // The saved password goes only to the server it was given for.
        let password = match f.password.is_empty() {
            false => Some(f.password),
            true if same_login && side.source.has_password => None,
            true => Some(String::new()),
        };
        let mut s = side
            .connect(&doc, password.clone())
            .map_err(Refusal::wrong)?;
        let cat = s
            .catalog()
            .map_err(|e| Refusal::wrong(sentence(&e.to_string())))?;
        let tables = cat.tables.iter().filter(|t| !t.view).count();
        if tables == 0 {
            return Err(Refusal::wrong("Connected, but this login sees no tables."));
        }
        doc.about = Some(format!(
            "Connected to {}. {tables} tables can be read.",
            s.describe()
        ));
        doc.warning = matches!(s.access(), Ok(source::Access::CanWrite)).then(|| {
            "This login could also change data. The app only reads, but a login that can only read is safer. Ask whoever looks after the database for one.".into()
        });
        doc.notice = s.notice();
        doc.ready = true;
        doc.has_password = match &password {
            Some(p) => !p.is_empty(),
            None => true,
        };
        match password {
            Some(p) if !p.is_empty() => {
                secret::put(&self.id, &self.data, &p).map_err(Refusal::Broken)?
            }
            Some(_) => secret::drop(&self.id, &self.data).map_err(Refusal::Broken)?,
            None => {}
        }
        let to = s.describe();
        // Everybody takes the desk before the data; the other way round two requests wait for each other.
        drop(side);
        self.use_database(who, doc, to, Some(s))
    }
    /// Tally: the list of its open companies is all that is asked now. The books are read when the rules come.
    fn set_tally(&self, who: &Actor, mut doc: SourceDoc) -> Answer<Json> {
        doc.from = doc.from.trim().to_string();
        if !doc.from.is_empty() {
            let d = ["%d/%m/%Y", "%d.%m.%Y", "%d-%m-%Y", "%Y-%m-%d"]
                .iter()
                .find_map(|f| NaiveDate::parse_from_str(&doc.from, f).ok());
            let d = d.ok_or_else(|| Refusal::wrong("Write the date like 01/04/2026."))?;
            doc.from = d.to_string();
        }
        let at = tally_at(&doc).map_err(Refusal::wrong)?;
        let said = |e: source::Error| Refusal::wrong(sentence(&e.to_string()));
        let open = source::tally::companies(&at).map_err(said)?;
        let c = source::tally::choose(&at, &open).map_err(said)?;
        let date = |words: &str, d: Option<NaiveDate>| {
            d.map(|d| format!("{words} {}", d.format("%d/%m/%Y")))
        };
        let known = [
            date("books from", c.books_from),
            date("last voucher on", c.last_voucher).or(Some("no vouchers yet".into())),
        ];
        let known: Vec<String> = known.into_iter().flatten().collect();
        // From now on this company only, whatever else is opened in Tally.
        doc.database = c.name.clone();
        doc.place = String::new();
        doc.about = Some(format!(
            "Tally answers. “{}”: {}.",
            c.name,
            known.join(", ")
        ));
        (doc.warning, doc.notice) = (None, None);
        (doc.ready, doc.has_password) = (true, false);
        secret::drop(&self.id, &self.data).map_err(Refusal::Broken)?;
        source::tally::keep_only(&self.data.join(mirror::TALLY), &c).map_err(said)?;
        let to = doc.about.clone().unwrap_or_default();
        self.use_database(who, doc, to, None)
    }
    fn use_database(
        &self,
        who: &Actor,
        doc: SourceDoc,
        to: String,
        open: Option<Box<dyn source::Source>>,
    ) -> Answer<Json> {
        let mut desk = held(&self.desk);
        let mut side = held(&self.side);
        desk.store.write(vec![
            Op::Doc("source".into(), json!(doc)),
            log(who, now(), "database", None, None, json!({ "to": to })),
        ])?;
        side.open = open;
        side.source = doc.clone();
        side.seen = newest(Path::new(doc.place.trim())).filter(|_| doc.kind == "folder");
        (side.copy, side.mirror, side.failed) = (None, None, None);
        side.open_mirror();
        if side.mirror.is_none() {
            mirror::tidy(&self.data, None);
        }
        Ok(json!(doc))
    }
    pub fn upload(&self, who: &Actor, name: &str, bytes: &[u8]) -> Answer<Json> {
        admin(who)?;
        self.idle()?;
        let name = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
        let odd = |c: char| c.is_control() || "<>:\"|?*".contains(c);
        if !is_book(name)
            || name.starts_with('.')
            || name.contains(odd)
            || name.chars().count() > 150
        {
            return Err(Refusal::wrong("This is not the name of an Excel file."));
        }
        if bytes.len() > BIGGEST_BOOK {
            return Err(Refusal::wrong("This file is larger than 100 MB."));
        }
        let b = book::read(name, bytes);
        if let Some(p) = &b.problem {
            if b.sheets.is_empty() {
                return Err(Refusal::wrong(format!("{name} cannot be read: {p}")));
            }
        }
        let path = self.data.join("books").join(name);
        let half = self.data.join("books").join(format!("{name}.part"));
        std::fs::write(&half, bytes)
            .and_then(|_| std::fs::rename(&half, &path))
            .map_err(|e| Refusal::Broken(format!("The file could not be kept: {}", e.kind())))?;
        held(&self.side).regions = None;
        self.log_books(who, format!("{name} added"))?;
        Ok(self.books())
    }
    pub fn remove(&self, who: &Actor, a: &Json) -> Answer<Json> {
        admin(who)?;
        self.idle()?;
        let name = a["name"].as_str().unwrap_or("");
        let dir = self.data.join("books");
        if !book_names(&dir).iter().any(|n| n == name) {
            return Err(Refusal::NotFound("This file is not here.".into()));
        }
        std::fs::remove_file(dir.join(name))
            .map_err(|e| Refusal::Broken(format!("The file could not be removed: {}", e.kind())))?;
        held(&self.side).regions = None;
        self.log_books(who, format!("{name} taken away"))?;
        Ok(self.books())
    }
    fn log_books(&self, who: &Actor, did: String) -> Answer<()> {
        let op = log(who, now(), "books", None, None, json!({ "did": did }));
        Ok(held(&self.desk).store.write(vec![op])?)
    }
    fn idle(&self) -> Answer<()> {
        if held(&self.job).running {
            return Err(Refusal::Conflict(
                "The search is still running. Wait until it is done.".into(),
            ));
        }
        Ok(())
    }
    pub fn start(self: &Arc<Self>, who: &Actor) -> Answer<Json> {
        held(&self.side).quiet_now().map_err(Refusal::Conflict)?;
        let labels = [
            "Reading the Excel files",
            "Reading the database",
            "Finding the rule behind every column",
            "Testing the rules and looking for mistakes",
        ];
        self.work(who, "search", &labels, |o, who| o.search(who))
    }
    /// Take over the file that `engine prove --out` wrote.
    pub fn load_definitions(self: &Arc<Self>, who: &Actor, bytes: &[u8]) -> Answer<Json> {
        admin(who)?;
        let findings: Vec<Proven> = serde_json::from_slice(bytes).map_err(|e| {
            Refusal::wrong(format!(
                "This is not a file made by `engine prove --out`: {e}"
            ))
        })?;
        if findings.is_empty() {
            return Err(Refusal::wrong("There is no report in this file."));
        }
        if book_names(&self.data.join("books")).is_empty() {
            return Err(Refusal::wrong("Add the Excel files first."));
        }
        if !held(&self.side).source.ready {
            return Err(Refusal::wrong("Connect the database first."));
        }
        held(&self.side).quiet_now().map_err(Refusal::Conflict)?;
        let labels = [
            "Reading the Excel files",
            "Running the SELECTs over the old dates and setting them beside the files",
        ];
        let findings = findings.into_iter().map(Found::from).collect();
        self.work(who, "definitions", &labels, move |o, who| {
            o.take_over(who, findings)
        })
    }
    fn take_over(&self, who: &Actor, findings: Vec<Found>) -> Result<(), String> {
        let mut tool = {
            let side = held(&self.side);
            DataSide {
                data: self.data.clone(),
                id: self.id.clone(),
                source: side.source.clone(),
                copy: side.copy.clone(),
                quiet: side.quiet,
                ..DataSide::default()
            }
        };
        let lists = tool.regions()?;
        let findings = written::to_lists(findings, lists)?;
        let n: usize = lists.len();
        held(&self.job).next(Some(text::count(n, "list")));
        // One copy for all of them.
        let sqls = findings.iter().filter_map(|f| f.finding.sql.as_ref());
        let sqls: Vec<WrittenSql> = sqls.filter(|s| tool.needs_copy(s)).cloned().collect();
        let tally = tool.tally();
        if !sqls.is_empty() {
            let mut say = |t: String| {
                held(&self.job).say(match tally {
                    true => t,
                    false => format!("Copying the tables these SELECTs need: {t}"),
                })
            };
            tool.mirror(&sqls, Clock::now().date_naive(), true, &mut say)?;
        }
        // The tables themselves are only needed for rules of the finder.
        let db = match findings.iter().all(|f| f.finding.rowset.is_none()) {
            true => Arc::default(),
            false => tool.database()?,
        };
        let from = Come::Definitions;
        held(&self.desk)
            .install(&mut tool, who, now(), &db, findings, from, |t| {
                held(&self.job).say(t.to_string())
            })
            .map_err(|e| e.json()["error"].as_str().unwrap_or("").to_string())?;
        let mut side = held(&self.side);
        (side.mirror, side.failed) = (None, None);
        Ok(())
    }
    /// The first copy of a day is made at night, so that the morning finds it. Only when copies are in use.
    pub fn copy_of_the_night(&self) {
        if held(&self.job).running {
            return;
        }
        let mut side = held(&self.side);
        if !side.on_server() && !side.tally() {
            return;
        }
        side.open_mirror();
        let n = Clock::now();
        let old = |m: &(Box<dyn source::Source>, Note)| m.1.day < n.date_naive();
        let wait = side
            .failed
            .as_ref()
            .is_some_and(|f| f.0.elapsed().as_secs() < AGAIN);
        if wait || !side.mirror.as_ref().is_some_and(old) || side.quiet_now().is_err() {
            return;
        }
        let t = Instant::now();
        let ok =
            side.mirror(&[], n.date_naive(), false, &mut |_| {}).is_ok() && side.failed.is_none();
        self.log
            .line("copy", if ok { 200 } else { 500 }, t.elapsed().as_millis());
    }
    /// One long piece of work at a time, with its progress to look at.
    fn work(
        self: &Arc<Self>,
        who: &Actor,
        name: &'static str,
        labels: &[&str],
        f: impl FnOnce(&Office, &Actor) -> Result<(), String> + Send + 'static,
    ) -> Answer<Json> {
        admin(who)?;
        {
            let mut j = held(&self.job);
            if j.running {
                return Ok(json!(*j));
            }
            *j = Job {
                since: Some(Instant::now()),
                running: true,
                steps: labels
                    .iter()
                    .enumerate()
                    .map(|(i, l)| Step {
                        label: l.to_string(),
                        state: if i == 0 { "run" } else { "wait" },
                        detail: None,
                    })
                    .collect(),
                ..Job::default()
            };
        }
        let (office, who) = (self.clone(), who.clone());
        std::thread::spawn(move || {
            let t = Instant::now();
            let work = std::panic::AssertUnwindSafe(|| f(&office, &who));
            let r = std::panic::catch_unwind(work).unwrap_or_else(|_| {
                Err(
                    "The work broke off because of a fault in the engine. Nothing was changed."
                        .into(),
                )
            });
            let mut j = held(&office.job);
            j.running = false;
            j.part = None;
            match r {
                Ok(()) => {
                    j.next(None);
                    j.finished = true;
                }
                Err(e) => {
                    if let Some(s) = j.steps.iter_mut().find(|s| s.state == "run") {
                        s.state = "fail";
                    }
                    j.error = Some(e);
                }
            }
            let status = if j.error.is_none() { 200 } else { 500 };
            office.log.line(name, status, t.elapsed().as_millis());
        });
        Ok(json!(*held(&self.job)))
    }
    fn search(&self, who: &Actor) -> Result<(), String> {
        // Its own connection, so that the daily work goes on meanwhile.
        let (doc, mut s) = {
            let mut side = held(&self.side);
            if side.tally() {
                let mut say = |t: String| held(&self.job).say(t);
                side.mirror(&[], Clock::now().date_naive(), false, &mut say)?;
            }
            (side.source.clone(), side.connect(&side.source, None)?)
        };
        if !doc.ready {
            return Err("No database is set up yet.".into());
        }
        let (regions, notes) = read_books(&self.data.join("books"))?;
        if regions.is_empty() {
            return Err(format!(
                "No list was found in the Excel files. {}",
                notes.join(" ")
            ));
        }
        let lines: usize = regions.iter().map(|r| r.rows.len()).sum();
        let about = format!(
            "{}, {}. {}",
            text::count(regions.len(), "list"),
            text::count(lines, "row"),
            notes.join(" ")
        );
        held(&self.job).next(Some(about.trim().to_string()));
        let server = matches!(doc.kind.as_str(), "mssql" | "mysql" | "postgres");
        let wanted = if server { &regions[..] } else { &[] };
        // The search packs the tables. A file is read table by table for that and once more afterwards, so
        // that it is never in memory twice; a server is asked only once.
        let (store, raw, left) = match server {
            true => {
                let (db, left) = load(s.as_mut(), wanted, &mut |t| held(&self.job).say(t))?;
                (find::Store::of(&db), Some(db), left)
            }
            false => (pack(s.as_mut(), &|t| held(&self.job).say(t))?, None, vec![]),
        };
        let rows: usize = store.tables.iter().map(|t| t.rows).sum();
        let mut about = format!(
            "{}, {}",
            text::count(store.tables.len(), "table"),
            text::count(rows, "row")
        );
        if !left.is_empty() {
            about += &format!(". Not read: {}", left.join("; "));
        }
        held(&self.job).next(Some(about));
        let findings = find::find_in(&store, &regions, &find::Opts::default(), &|_, part| {
            let (part, next, say) = progress(&regions, part);
            let mut j = held(&self.job);
            j.say(say);
            (j.part, j.next) = (Some(part), Some(next));
        });
        drop(store);
        held(&self.job).next(Some(format!("{} reports", findings.len())));
        let db = match raw {
            Some(db) => db,
            None => load(s.as_mut(), &[], &mut |_| {})?.0,
        };
        let db = Arc::new(db);
        drop(s);
        let mut tool = DataSide {
            data: self.data.clone(),
            id: self.id.clone(),
            source: doc,
            copy: Some((db.clone(), Instant::now(), Instant::now())),
            regions: Some(
                regions
                    .into_iter()
                    .map(|r| (r.id.clone(), Arc::new(r)))
                    .collect(),
            ),
            ..DataSide::default()
        };
        // Worked out aside, then kept in one go.
        let mut desk = held(&self.desk);
        desk.install(&mut tool, who, now(), &db, findings, Come::Search, |t| {
            held(&self.job).say(t.to_string())
        })
        .map_err(|e| e.json()["error"].as_str().unwrap_or("").to_string())?;
        std::mem::drop(desk);
        let mut side = held(&self.side);
        side.copy = tool.copy;
        side.regions = tool.regions;
        Ok(())
    }
    pub fn progress(&self) -> Json {
        let mut j = held(&self.job);
        if j.running {
            j.seconds = j.since.map_or(0, |t| t.elapsed().as_secs());
        }
        json!(*j)
    }
    pub fn clear(&self) -> Json {
        let mut j = held(&self.job);
        if !j.running {
            *j = Job::default();
        }
        json!(*j)
    }

    // ------------------------------------------------------------ backups
    pub fn backup(&self, day: NaiveDate, again: bool) -> Answer<()> {
        let dir = self.data.join("backups");
        let mut path = dir.join(format!("company-{day}.db"));
        if path.exists() {
            if !again {
                return Ok(());
            }
            path = dir.join(format!(
                "company-{day}-{}.db",
                Clock::now().format("%H%M%S")
            ));
        }
        held(&self.desk).store.copy_to(&path)?;
        tidy(&dir, ".db", BACKUPS);
        Ok(())
    }
    pub fn backups(&self) -> Json {
        let mut all: Vec<_> = std::fs::read_dir(self.data.join("backups"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                let at: chrono::DateTime<Utc> = m.modified().ok()?.into();
                let name = e.file_name().into_string().ok()?;
                name.ends_with(".db").then_some((at, name, m.len()))
            })
            .collect();
        all.sort_by(|a, b| b.0.cmp(&a.0));
        json!(all
            .into_iter()
            .map(|(at, name, size)| json!({"at": at, "name": name, "size": size}))
            .collect::<Vec<_>>())
    }
}
/// A fault in one request must not lock everybody else out.
pub fn held<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
