//! A small copy of a database server, for SELECTs that were written and proven in SQLite. They run on the copy as
//! they are; nothing translates them. Only the tables and columns they name are read, through the plan of `source`
//! that keeps to indexes, and the copy says when it was made.
use super::auth;
use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use model::*;
use rusqlite::types::Value as Lite;
use serde::{Deserialize, Serialize};
use source::plan::{How, Plan, Progress, Step};
use source::{Catalog, Filter, Read, Source, TableInfo};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// A table up to here may be read from end to end when no index leads to the dates.
const WHOLE_ROWS: u64 = 1_000_000;
const NOTE: &str = "copy.json";
/// A renewal reads the days since the last copy and this many before it: what is entered late or changed in
/// the first weeks. Older rows stay as they were read.
const MARGIN: u64 = 35;
/// And this many after it, as the first copy does: entries dated ahead.
const AHEAD: u64 = 15;
/// Rows older than that can be changed too, so once in so many days everything is read again.
pub const WHOLE_AFTER: i64 = 7;
/// Up to here a table without a useful index is read whole each time.
const EACH_TIME: u64 = 200_000;
/// More rows than this that vanished from the days read again: not a slip, better read everything.
const GONE: usize = 5_000;

/// What is known about the copy; kept beside it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub file: String,
    /// When the reading began: what was entered later is not in it.
    pub at: DateTime<Utc>,
    /// The same moment as a date on this computer.
    pub day: NaiveDate,
    /// Which database it is of.
    pub of: String,
    /// The SELECTs it was made for.
    pub queries: Vec<String>,
    /// The columns they give.
    pub gives: Vec<String>,
    pub tables: Vec<String>,
    /// Rows in the copy.
    pub rows: u64,
    /// Rows the last reading brought.
    pub read: u64,
    pub seconds: f64,
    /// When everything was read, not only the last days.
    pub whole: DateTime<Utc>,
    /// How it was read, for the next time.
    pub plan: Option<Plan>,
}
impl Note {
    pub fn load(dir: &Path) -> Option<Note> {
        let n: Note = serde_json::from_slice(&std::fs::read(dir.join(NOTE)).ok()?).ok()?;
        dir.join(&n.file).is_file().then_some(n)
    }
}
/// The hours in which the server is left alone; they may pass midnight.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quiet {
    pub from: NaiveTime,
    pub to: NaiveTime,
}
impl Quiet {
    pub fn holds(&self, t: NaiveTime) -> bool {
        match self.from <= self.to {
            true => self.from <= t && t < self.to,
            false => t >= self.from || t < self.to,
        }
    }
    pub fn say(&self) -> String {
        format!(
            "Between {} and {} the server is left alone, as set under Set up.",
            self.from.format("%H:%M"),
            self.to.format("%H:%M")
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Part {
    /// A name or a word of SQL, in small letters.
    Word(String),
    Text(String),
    Sign(char),
}
fn parts(q: &str) -> Vec<Part> {
    let c: Vec<char> = q.chars().collect();
    let (mut out, mut i) = (vec![], 0);
    while i < c.len() {
        let close = match c[i] {
            '\'' | '"' | '`' => Some(c[i]),
            '[' => Some(']'),
            _ => None,
        };
        let two = (c[i], c.get(i + 1).copied().unwrap_or(' '));
        if two == ('-', '-') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if two == ('/', '*') {
            i += 2;
            while i + 1 < c.len() && (c[i], c[i + 1]) != ('*', '/') {
                i += 1;
            }
            i += 2;
        } else if let Some(z) = close {
            let from = i + 1;
            i = from;
            while i < c.len() && c[i] != z {
                i += 1;
            }
            let t: String = c[from.min(i)..i].iter().collect();
            out.push(match z {
                '\'' => Part::Text(t),
                _ => Part::Word(t.to_lowercase()),
            });
            i += 1;
        } else if c[i].is_alphanumeric() || c[i] == '_' {
            let from = i;
            while i < c.len() && (c[i].is_alphanumeric() || "_$#".contains(c[i])) {
                i += 1;
            }
            let t: String = c[from..i].iter().collect();
            out.push(Part::Word(t.to_lowercase()));
        } else {
            if !c[i].is_whitespace() {
                out.push(Part::Sign(c[i]));
            }
            i += 1;
        }
    }
    out
}
/// What the SELECTs say about the database.
#[derive(Debug, Default)]
struct Names {
    words: HashSet<String>,
    /// Columns that are not named can change the rows: `SELECT DISTINCT *`.
    all: bool,
    /// How a yes-or-no column is written where the SELECTs were proven: `active = 't'`.
    yes_no: HashMap<String, (&'static str, &'static str)>,
    /// They compare with a text that ends in a space, so such spaces were there where they were proven.
    spaces: bool,
    /// Yes-or-no columns that the server keeps as the numbers 0 and 1, as MySQL does.
    flags: HashSet<String>,
}
const YES_NO: [(&str, &str); 8] = [
    ("t", "f"),
    ("T", "F"),
    ("true", "false"),
    ("TRUE", "FALSE"),
    ("y", "n"),
    ("Y", "N"),
    ("yes", "no"),
    ("Yes", "No"),
];
fn names(queries: &[String]) -> Names {
    let mut out = Names::default();
    for q in queries {
        let p = parts(q);
        let word =
            |i: usize, all: &[&str]| matches!(&p[i], Part::Word(w) if all.contains(&w.as_str()));
        let star = (1..p.len()).any(|i| {
            p[i] == Part::Sign('*')
                && (word(i - 1, &["select", "distinct", "all"])
                    || matches!(p[i - 1], Part::Sign(',' | '.')))
        });
        let whole = ["distinct", "union", "except", "intersect"];
        out.all |= (0..p.len()).any(|i| word(i, &["natural"]) || star && word(i, &whole));
        out.spaces |= p.iter().enumerate().any(|(i, x)| {
            let sign = |j: usize| matches!(p.get(j), Some(Part::Sign('=' | ',' | '(')));
            let t = matches!(x, Part::Text(t) if t.ends_with(' ') && !t.trim().is_empty());
            t && i > 0 && sign(i - 1)
        });
        for (i, x) in p.iter().enumerate() {
            let Part::Word(w) = x else { continue };
            out.words.insert(w.clone());
            // `active = 't'`, `active IN ('t')`, `COALESCE(active, 'f')`
            let near = p[i + 1..].iter().take(4).find(|y| {
                !matches!(y, Part::Sign(_))
                    && !matches!(y, Part::Word(w) if ["in", "not", "is"].contains(&w.as_str()))
            });
            if let Some(Part::Text(t)) = near {
                if let Some(form) = YES_NO.iter().find(|f| f.0 == t || f.1 == t) {
                    out.yes_no.entry(w.clone()).or_insert(*form);
                }
            }
        }
    }
    out
}
/// The tables the SELECTs name. A name too many costs a table; one that two schemas have is not guessed.
fn wanted(cat: &Catalog, words: &HashSet<String>) -> Result<Vec<TableInfo>, String> {
    let mut out: Vec<TableInfo> = vec![];
    for t in &cat.tables {
        let bare = t.table.to_lowercase();
        if !words.contains(&bare) {
            continue;
        }
        if let Some(o) = out.iter().find(|o| o.table.to_lowercase() == bare) {
            return Err(format!("Two tables of the database are called {}: {} and {}. A login that sees only the right one settles it.", t.table, o.name, t.name));
        }
        out.push(t.clone());
    }
    match out.is_empty() {
        true => Err("None of the tables in the definitions is in this database.".into()),
        false => Ok(out),
    }
}

/// Reads the server and writes the copy. `regions`: the old workbooks, which say how far back to go.
pub fn make(
    s: &mut dyn Source,
    dir: &Path,
    regions: &[Region],
    mut note: Note,
    say: &mut dyn FnMut(String),
) -> Result<Note, String> {
    let wrong = |e: source::Error| super::office::sentence(&e.to_string());
    let cat = s.catalog().map_err(wrong)?;
    let mut said = names(&note.queries);
    said.words
        .extend(note.gives.iter().map(|w| w.to_lowercase()));
    let cat = part_of(&cat, &mut said)?;
    let (words, all) = (&said.words, said.all);
    let mut hints = source::plan::Hints::from_regions(regions);
    hints.to = hints.to.max(Some(note.day));
    let mut tell = |p: &Progress| {
        say(format!("{} of {} tables: {}", p.done, p.of, p.doing));
        true
    };
    let mut plan = source::plan::plan_copy(s, &cat, &hints, &mut tell).map_err(wrong)?;
    plan.steps.retain(|x| !x.heavy);
    for t in &cat.tables {
        if plan.steps.iter().any(|x| x.table == t.name) {
            continue;
        }
        if t.rows.is_some_and(|n| n > WHOLE_ROWS) {
            return Err(format!("The table {} is too big to read as a whole, and no index leads to its dates. Definitions written for this kind of server do not need a copy.", t.name));
        }
        plan.steps.push(Step {
            table: t.name.clone(),
            how: How::Whole,
            left_out: vec![],
            rows: t.rows.unwrap_or(0),
            bytes: t.bytes.unwrap_or(0),
            seconds: 1.0,
            heavy: false,
            why: String::new(),
        });
    }
    // Columns nobody asks for stay behind, and one that is asked for comes even when it is always empty.
    for x in &mut plan.steps {
        let Some(t) = cat.table(&x.table) else {
            continue;
        };
        let by = match &x.how {
            How::Days { column, .. } | How::Keys { column, .. } => Some(column.clone()),
            _ => None,
        };
        let linked = |c: &String| {
            let ends = cat.links.iter().chain(&plan.links);
            ends.into_iter().any(|l| {
                l.from_table == t.name && l.from_columns.contains(c)
                    || l.to_table == t.name && l.to_columns.contains(c)
            })
        };
        let named = |c: &String| words.contains(&c.to_lowercase());
        x.left_out.retain(|c| !named(c));
        if !all {
            for c in &t.columns {
                let keep = named(&c.name)
                    || c.primary_key
                    || by.as_ref() == Some(&c.name)
                    || linked(&c.name);
                if !keep && !x.left_out.contains(&c.name) {
                    x.left_out.push(c.name.clone());
                }
            }
        }
    }
    let got = fetch(s, &cat, &plan, &mut tell)?;
    note.file = file_name()?;
    write(&dir.join(&note.file), &got.database, &cat, &said)
        .map_err(|e| format!("The copy of the database could not be written: {e}"))?;
    note.tables = cat.tables.iter().map(|t| t.table.clone()).collect();
    (note.rows, note.read, note.seconds) = (got.rows, got.rows, got.seconds);
    (note.whole, note.plan) = (note.at, Some(plan));
    keep(dir, note)
}
/// The tables that the SELECTs name, and the links between them.
fn part_of(cat: &Catalog, said: &mut Names) -> Result<Catalog, String> {
    let tables = wanted(cat, &said.words)?;
    let flag = |c: &&source::ColumnInfo| c.declared.to_lowercase().starts_with("tinyint(1)");
    let flags = tables.iter().flat_map(|t| &t.columns).filter(flag);
    said.flags = flags.map(|c| c.name.to_lowercase()).collect();
    let here = |n: &String| tables.iter().any(|t| &t.name == n);
    Ok(Catalog {
        links: (cat.links.iter())
            .filter(|l| here(&l.from_table) && here(&l.to_table))
            .cloned()
            .collect(),
        tables,
    })
}
/// Carry a plan out; a copy that lacks something is none.
fn fetch(
    s: &mut dyn Source,
    cat: &Catalog,
    plan: &Plan,
    tell: &mut dyn FnMut(&Progress) -> bool,
) -> Result<source::plan::Copied, String> {
    let got = source::plan::copy(s, cat, plan, &[], tell)
        .map_err(|e| super::office::sentence(&e.to_string()))?;
    if let Some((t, why)) = got.left.first() {
        return Err(format!("The table {t} could not be copied: {why}."));
    }
    let here = |t: &&TableInfo| got.database.tables.iter().any(|x| x.name == t.name);
    match cat.tables.iter().find(|t| !here(t)) {
        Some(t) => Err(format!("The table {} could not be copied.", t.name)),
        None => Ok(got),
    }
}
fn file_name() -> Result<String, String> {
    let tag = auth::random::<4>().map_err(|_| "no random numbers")?;
    Ok(format!("copy-{}.db", auth::hex(&tag)))
}
fn keep(dir: &Path, note: Note) -> Result<Note, String> {
    // A new file each time: the old one may still be open. The note says which one counts.
    let half = dir.join("copy.json.part");
    std::fs::write(&half, serde_json::json!(note).to_string())
        .and_then(|_| std::fs::rename(&half, dir.join(NOTE)))
        .map_err(|e| format!("The copy of the database could not be kept: {}", e.kind()))?;
    tidy(dir, Some(&note.file));
    Ok(note)
}
/// Old copies go, except the one that counts.
pub fn tidy(dir: &Path, but: Option<&str>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with("copy-") && n.contains(".db") && Some(n.as_str()) != but {
            let _ = std::fs::remove_file(e.path());
        }
    }
}
fn q(n: &str) -> String {
    format!("\"{}\"", n.replace('"', "\"\""))
}
/// Rows as the SELECTs expect them.
fn put(
    c: &rusqlite::Connection,
    name: &str,
    t: &Table,
    said: &Names,
    keep: impl Fn(usize) -> bool,
) -> rusqlite::Result<()> {
    if t.rows == 0 {
        return Ok(());
    }
    let columns: Vec<String> = t.columns.iter().map(|c| q(&c.name)).collect();
    let marks = vec!["?"; columns.len()].join(",");
    let columns = columns.join(",");
    let mut put = c.prepare(&format!("INSERT INTO {name} ({columns}) VALUES ({marks})"))?;
    let forms: Vec<_> = (t.columns.iter())
        .map(|c| said.yes_no.get(&c.name.to_lowercase()))
        .collect();
    let flags: Vec<bool> = (t.columns.iter())
        .map(|c| said.flags.contains(&c.name.to_lowercase()))
        .collect();
    for r in (0..t.rows).filter(|r| keep(*r)) {
        for (i, c) in t.columns.iter().enumerate() {
            let v = match (&c.cells[r], forms[i]) {
                (Value::Bool(b), Some(f)) => Lite::Text(if *b { f.0 } else { f.1 }.into()),
                (Value::Int(n @ (0 | 1)), Some(f)) if flags[i] => {
                    Lite::Text(if *n == 1 { f.0 } else { f.1 }.into())
                }
                (v, _) => cell(v, said.spaces),
            };
            put.raw_bind_parameter(i + 1, v)?;
        }
        put.raw_execute()?;
    }
    Ok(())
}
fn write(path: &Path, db: &Database, cat: &Catalog, said: &Names) -> rusqlite::Result<()> {
    let mut c = rusqlite::Connection::open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    c.execute_batch("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF;")?;
    let tx = c.transaction()?;
    for t in &db.tables {
        let info = cat.table(&t.name);
        let name = q(info.map_or(&t.name, |i| &i.table));
        let defs: Vec<String> = (t.columns.iter())
            .map(|c| {
                let kind = match c.kind {
                    Kind::Bool => "BOOLEAN",
                    Kind::Int => "BIGINT",
                    Kind::Num => "DOUBLE",
                    Kind::Date => "DATE",
                    Kind::DateTime => "DATETIME",
                    Kind::Text => "TEXT",
                };
                format!("{} {kind}", q(&c.name))
            })
            .collect();
        tx.execute_batch(&format!("CREATE TABLE {name} ({})", defs.join(", ")))?;
        put(&tx, &name, t, said, |_| true)?;
        let key: Vec<String> = (info.iter())
            .flat_map(|i| &i.columns)
            .filter(|c| c.primary_key)
            .map(|c| c.name.clone())
            .collect();
        let has = |x: &&Vec<String>| {
            !x.is_empty() && (x.iter()).all(|c| t.columns.iter().any(|y| &y.name == c))
        };
        let ways = info.iter().flat_map(|i| &i.indexes).chain([&key]);
        let mut ways: Vec<_> = ways.filter(has).collect();
        ways.sort();
        ways.dedup();
        for (n, way) in ways.into_iter().enumerate() {
            let on: Vec<String> = way.iter().map(|c| q(c)).collect();
            let own = q(&format!("way {n} {}", t.name));
            tx.execute_batch(&format!("CREATE INDEX {own} ON {name} ({})", on.join(", ")))?;
        }
    }
    tx.commit()?;
    c.execute_batch("ANALYZE")
}
/// Dates are texts in SQLite: `2026-07-01`, and with a time where the server keeps one. Servers take `A1` and
/// `A1  ` for the same code and SQLite does not, so spaces at the end go unless the SELECTs count on them.
fn cell(v: &Value, spaces: bool) -> Lite {
    match v {
        Value::Null => Lite::Null,
        Value::Bool(b) => Lite::Integer(i64::from(*b)),
        Value::Int(i) => Lite::Integer(*i),
        Value::Num(n) => Lite::Real(*n),
        Value::Text(t) if spaces => Lite::Text(t.to_string()),
        Value::Text(t) => Lite::Text(t.trim_end_matches(' ').to_string()),
        Value::Date(d) => Lite::Text(d.to_string()),
        Value::DateTime(d) => Lite::Text(d.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
    }
}

/// Which of the rows of a step are read again.
enum Again {
    All,
    From { column: String, from: Lite },
    LinesOf(Link),
}
type Key = Vec<Value>;
fn spelled(k: &Key) -> Vec<String> {
    k.iter()
        .map(|v| match cell(v, false) {
            Lite::Integer(i) => i.to_string(),
            Lite::Real(n) if n.fract() == 0.0 && n.abs() < 9e15 => (n as i64).to_string(),
            Lite::Real(n) => n.to_string(),
            Lite::Text(t) => t.to_lowercase(),
            _ => String::new(),
        })
        .collect()
}
fn value(v: Lite, kind: Option<Kind>) -> Value {
    if let (Lite::Text(t), Some(Kind::Date | Kind::DateTime)) = (&v, kind) {
        let day = || t.parse().map(Value::Date);
        let form = "%Y-%m-%d %H:%M:%S%.f";
        let moment = chrono::NaiveDateTime::parse_from_str(t, form).map(Value::DateTime);
        return moment.or_else(|_| day()).unwrap_or(Value::Null);
    }
    match v {
        Lite::Integer(i) => Value::Int(i),
        Lite::Real(n) => Value::Num(n),
        Lite::Text(t) => Value::text(t),
        _ => Value::Null,
    }
}
fn at(t: &Table, columns: &[String]) -> Option<Vec<usize>> {
    let find = |c: &String| (t.columns.iter()).position(|x| x.name.eq_ignore_ascii_case(c));
    columns.iter().map(find).collect()
}
fn keys(t: &Table, columns: &[String]) -> Vec<Key> {
    let Some(at) = at(t, columns) else {
        return vec![];
    };
    (0..t.rows)
        .map(|r| at.iter().map(|c| t.columns[*c].cells[r].clone()).collect())
        .collect()
}
fn primary(t: &TableInfo) -> Vec<String> {
    let key = t.columns.iter().filter(|c| c.primary_key);
    key.map(|c| c.name.clone()).collect()
}
/// Puts keys into a small table of their own and removes the rows that have one of them. Returns the keys `give`
/// of the rows that went.
fn remove(
    c: &rusqlite::Connection,
    name: &str,
    columns: &[String],
    of: &[Key],
    spaces: bool,
    give: &[(String, Option<Kind>)],
) -> rusqlite::Result<Vec<Key>> {
    if of.is_empty() || columns.is_empty() {
        return Ok(vec![]);
    }
    let names: Vec<String> = (0..columns.len()).map(|i| format!("k{i}")).collect();
    let names = names.join(",");
    c.execute_batch(&format!(
        "DROP TABLE IF EXISTS temp.gone; CREATE TEMP TABLE gone ({names}); CREATE INDEX temp.g ON gone ({names})"
    ))?;
    let marks = vec!["?"; columns.len()].join(",");
    let mut into = c.prepare(&format!("INSERT INTO temp.gone VALUES ({marks})"))?;
    for k in of {
        let k = k.iter().map(|v| cell(v, spaces));
        into.execute(rusqlite::params_from_iter(k))?;
    }
    let same: Vec<String> = (columns.iter().enumerate())
        .map(|(i, x)| format!("g.k{i} = {name}.{}", q(x)))
        .collect();
    let that = format!(
        "EXISTS (SELECT 1 FROM temp.gone g WHERE {})",
        same.join(" AND ")
    );
    take_out(c, name, &that, &[], give)
}
fn take_out(
    c: &rusqlite::Connection,
    name: &str,
    that: &str,
    with: &[Lite],
    give: &[(String, Option<Kind>)],
) -> rusqlite::Result<Vec<Key>> {
    let mut out = vec![];
    if !give.is_empty() {
        let ways: Vec<String> = give.iter().map(|x| q(&x.0)).collect();
        let mut ask = c.prepare(&format!(
            "SELECT {} FROM {name} WHERE {that}",
            ways.join(",")
        ))?;
        let mut rows = ask.query(rusqlite::params_from_iter(with))?;
        while let Some(r) = rows.next()? {
            let one = |(i, g): (usize, &(String, Option<Kind>))| r.get(i).map(|v| value(v, g.1));
            out.push(
                give.iter()
                    .enumerate()
                    .map(one)
                    .collect::<rusqlite::Result<Key>>()?,
            );
        }
    }
    let gone = format!("DELETE FROM {name} WHERE {that}");
    c.execute(&gone, rusqlite::params_from_iter(with))?;
    Ok(out)
}
/// The first key of the last days in a table whose whole-number key grows with one of its dates.
fn first_key(
    c: &rusqlite::Connection,
    t: &TableInfo,
    key: &str,
    from: NaiveDate,
) -> rusqlite::Result<Option<i64>> {
    let (name, k) = (q(&t.table), q(key));
    let here = columns_of(c, &name)?;
    let one = |sql: String, with: &[Lite]| -> rusqlite::Result<Option<i64>> {
        c.query_row(&sql, rusqlite::params_from_iter(with), |r| r.get(0))
    };
    let (mut best, mut still) = (None, false);
    for d in &t.columns {
        if !matches!(d.kind, Kind::Date | Kind::DateTime) || !here.contains(&d.name) {
            continue;
        }
        let (d, day) = (q(&d.name), Lite::Text(from.to_string()));
        let n = one(
            format!("SELECT count(*) FROM {name} WHERE {d} >= ?1"),
            &[day.clone()],
        )?;
        let n = n.unwrap_or(0);
        still |= n == 0;
        // Two rows in a hundred may carry a date of now on an old key.
        let first = one(
            format!("SELECT min(k) FROM (SELECT {k} AS k FROM {name} WHERE {d} >= ?1 ORDER BY {k} LIMIT -1 OFFSET ?2)"),
            &[day, Lite::Integer(n / 50)],
        )?;
        let Some(first) = first else { continue };
        let after = one(
            format!("SELECT count(*) FROM {name} WHERE {k} >= ?1"),
            &[Lite::Integer(first)],
        )?;
        if after.unwrap_or(0) * 9 <= n * 10 && best.is_none_or(|b| first < b) {
            best = Some(first);
        }
    }
    match best {
        // Nothing came in those days: only what is new since.
        None if still => one(format!("SELECT max({k}) FROM {name}"), &[]),
        best => Ok(best),
    }
}
fn columns_of(c: &rusqlite::Connection, name: &str) -> rusqlite::Result<HashSet<String>> {
    let mut ask = c.prepare(&format!("PRAGMA table_info({name})"))?;
    let all = ask.query_map([], |r| r.get(1))?;
    all.collect()
}

/// The copy of last time with the last days read again. `None`: it cannot be done this way, everything must be
/// read. The old copy stays as it is until the new one counts.
pub fn renew(
    s: &mut dyn Source,
    dir: &Path,
    old: &Note,
    mut note: Note,
    say: &mut dyn FnMut(String),
) -> Result<Option<Note>, String> {
    let Some(mut plan) = old.plan.clone() else {
        return Ok(None);
    };
    let wrong = |e: source::Error| super::office::sentence(&e.to_string());
    let lost = |e: rusqlite::Error| format!("The copy of the database could not be renewed: {e}");
    let mut said = names(&note.queries);
    said.words
        .extend(note.gives.iter().map(|w| w.to_lowercase()));
    let cat = part_of(&s.catalog().map_err(wrong)?, &mut said)?;
    // Another table, or a column that came or went: begin anew.
    if cat.tables.len() != plan.steps.len()
        || !(plan.steps.iter()).all(|x| cat.tables.iter().any(|t| t.name == x.table))
    {
        return Ok(None);
    }
    note.file = file_name()?;
    let path = dir.join(&note.file);
    std::fs::copy(dir.join(&old.file), &path).map_err(|e| {
        format!(
            "The copy of the database could not be renewed: {}",
            e.kind()
        )
    })?;
    let mut c = rusqlite::Connection::open(&path).map_err(lost)?;
    c.execute_batch("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF;")
        .map_err(lost)?;
    let from = old.day.min(note.day) - chrono::Days::new(MARGIN);
    let to = note.day + chrono::Days::new(AHEAD);
    let mut again: Vec<Again> = vec![];
    for x in &mut plan.steps {
        let Some(t) = cat.table(&x.table) else {
            return Ok(None);
        };
        let here = columns_of(&c, &q(&t.table)).map_err(lost)?;
        let asked = t.columns.iter().filter(|c| !x.left_out.contains(&c.name));
        if asked.count() != here.len() {
            return Ok(None);
        }
        let kind = |c: &str| t.column(c).map(|c| c.kind);
        let one = match &primary(t)[..] {
            [k] if kind(k) == Some(Kind::Int) => Some(k.clone()),
            _ => None,
        };
        let by_key = match &x.how {
            How::Keys { column, .. } => Some(column.clone()),
            How::Whole if x.rows > EACH_TIME => one,
            _ => None,
        };
        if let Some(k) = by_key {
            let Some(first) = first_key(&c, t, &k, from).map_err(lost)? else {
                again.push(Again::All);
                if matches!(x.how, How::Keys { .. }) {
                    return Ok(None);
                }
                continue;
            };
            let newest = Read {
                table: t.name.clone(),
                columns: vec![k.clone()],
                newest_by: Some(k.clone()),
                limit: Some(1),
                ..Read::default()
            };
            let last = s.read(&newest).map_err(wrong)?.table;
            let last = last.columns.first().and_then(|c| c.cells.first()?.as_f64());
            let last = last.map_or(first, |n| (n as i64).max(first));
            x.rows = (last - first).max(0) as u64 + 1;
            x.how = How::Keys {
                column: k.clone(),
                from: first,
                to: last,
            };
            again.push(Again::From {
                column: k,
                from: Lite::Integer(first),
            });
            continue;
        }
        again.push(match &mut x.how {
            How::Days {
                column,
                from: a,
                to: z,
            } => {
                let start = match kind(column) {
                    Some(Kind::Date | Kind::DateTime | Kind::Text) => Lite::Text(from.to_string()),
                    Some(Kind::Int) => {
                        Lite::Integer(from.format("%Y%m%d").to_string().parse().unwrap_or(0))
                    }
                    _ => return Ok(None),
                };
                let days = |a: NaiveDate, z: NaiveDate| (z - a).num_days().max(1) as u64;
                x.rows = x.rows * days(from, to) / days(*a, *z).max(1) + 1;
                (*a, *z) = (from, to);
                Again::From {
                    column: column.clone(),
                    from: start,
                }
            }
            How::LinesOf { link } => Again::LinesOf(link.clone()),
            _ => Again::All,
        });
    }
    let mut tell = |p: &Progress| {
        say(format!("{} of {} tables: {}", p.done, p.of, p.doing));
        true
    };
    let got = source::plan::copy(s, &cat, &plan, &[], &mut tell).map_err(wrong)?;
    if !got.left.is_empty() {
        return Ok(None);
    }
    (note.read, note.seconds) = (got.rows, got.seconds);
    let tx = c.transaction().map_err(lost)?;
    // Rows that left the days read again, by table: their lines go too.
    let mut left: HashMap<String, Vec<(Key, Key)>> = HashMap::new();
    for (x, how) in plan.steps.iter().zip(&again) {
        let read = |n: &str| got.database.tables.iter().find(|t| t.name == n);
        let none = Table::default();
        let (t, new) = match (cat.table(&x.table), read(&x.table), how) {
            (Some(t), Some(new), _) => (t, new),
            // No header in these days, so no lines.
            (Some(t), None, Again::LinesOf(_)) => (t, &none),
            _ => return Ok(None),
        };
        let (name, key) = (q(&t.table), primary(t));
        // What lines of this table call it by.
        let called: Vec<&Link> = (again.iter())
            .filter_map(|a| match a {
                Again::LinesOf(l) if l.to_table == t.name => Some(l),
                _ => None,
            })
            .collect();
        let calls = called.iter().flat_map(|l| &l.to_columns);
        let give = key
            .iter()
            .chain(calls)
            .map(|c| (c.clone(), t.column(c).map(|c| c.kind)));
        let give: Vec<_> = give.collect();
        let (mut went, mut alone) = (vec![], key.clone());
        match how {
            Again::All => {
                (tx.execute(&format!("DELETE FROM {name}"), [])).map_err(lost)?;
                alone.clear();
            }
            Again::From { column, from } => {
                let that = format!("{} >= ?1", q(column));
                went = take_out(&tx, &name, &that, &[from.clone()], &give).map_err(lost)?;
            }
            Again::LinesOf(l) => {
                let head = read(&l.to_table);
                let mut of = head.map_or(vec![], |h| keys(h, &l.to_columns));
                let n = l.to_columns.len();
                for (_, k) in left.get(&l.to_table).into_iter().flatten() {
                    // The names of all that call this header lie one after another.
                    let calls = plan.steps.iter().filter_map(|x| match &x.how {
                        How::LinesOf { link } if link.to_table == l.to_table => Some(link),
                        _ => None,
                    });
                    let skip: usize = (calls.take_while(|o| *o != l))
                        .map(|o| o.to_columns.len())
                        .sum();
                    of.extend(k.get(skip..skip + n).map(<[Value]>::to_vec));
                }
                went =
                    remove(&tx, &name, &l.from_columns, &of, said.spaces, &give).map_err(lost)?;
            }
        }
        if alone.is_empty() && !matches!(how, Again::All) {
            // Without a key a row is known only by how others call it.
            let call = plan.links.iter().find(|l| l.to_table == t.name);
            alone = call.map_or(vec![], |l| l.to_columns.clone());
        }
        if !alone.is_empty() {
            remove(&tx, &name, &alone, &keys(new, &alone), said.spaces, &[]).map_err(lost)?;
        }
        put(&tx, &name, new, &said, |_| true).map_err(lost)?;
        // A row that was in these days and is not any more was deleted, or got an older date.
        let have: HashSet<Vec<String>> = keys(new, &key).iter().map(spelled).collect();
        let mut gone: Vec<(Key, Key)> = (went.into_iter())
            .map(|mut k| {
                let calls = k.split_off(key.len());
                (k, calls)
            })
            .filter(|(k, _)| !key.is_empty() && !have.contains(&spelled(k)))
            .collect();
        if gone.len() > GONE {
            return Ok(None);
        }
        let mut older = HashSet::new();
        for some in gone.chunks(500) {
            let of = |i: usize| {
                let mut v: Vec<Value> = some.iter().map(|k| k.0[i].clone()).collect();
                v.sort_by(find::cell::cmp);
                v.dedup();
                v
            };
            let parts = key.iter().enumerate().map(|(i, c)| Filter::In {
                column: c.clone(),
                values: of(i),
            });
            let columns = (t.columns.iter().map(|c| c.name.clone()))
                .filter(|c| !x.left_out.contains(c))
                .collect();
            let found = s.read(&Read {
                table: t.name.clone(),
                columns,
                filter: Filter::And(parts.collect()),
                ..Read::default()
            });
            let found = found.map_err(wrong)?.table;
            let want: HashSet<Vec<String>> = some.iter().map(|k| spelled(&k.0)).collect();
            let is: Vec<Vec<String>> = keys(&found, &key).iter().map(spelled).collect();
            put(&tx, &name, &found, &said, |r| want.contains(&is[r])).map_err(lost)?;
            note.read += found.rows as u64;
            older.extend(is.into_iter().filter(|k| want.contains(k)));
        }
        gone.retain(|(k, _)| !older.contains(&spelled(k)));
        left.insert(t.name.clone(), gone);
    }
    tx.commit().map_err(lost)?;
    let mut rows = 0;
    for t in &cat.tables {
        let count = format!("SELECT count(*) FROM {}", q(&t.table));
        rows += (c.query_row(&count, [], |r| r.get::<_, i64>(0))).map_err(lost)? as u64;
    }
    drop(c);
    note.tables = cat.tables.iter().map(|t| t.table.clone()).collect();
    (note.rows, note.whole, note.plan) = (rows, old.whole, old.plan.clone());
    keep(dir, note).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_of_a_select() {
        let q = "SELECT f.id, \"Room No\", COUNT(*) -- not Hidden\n FROM Folio f JOIN [Guest] g ON g.id = f.guest * 2 WHERE x = 'Word' /* nor This */";
        let n = names(&[q.into()]);
        for x in ["folio", "guest", "room no", "id", "x"] {
            assert!(n.words.contains(x), "{x}");
        }
        for x in ["hidden", "word", "this"] {
            assert!(!n.words.contains(x), "{x}");
        }
        assert!(!n.all);
        let all = |q: &str| names(&[q.into()]).all;
        // what a star brings along unnamed cannot matter, unless rows are told apart by it
        assert!(!all("WITH a AS (SELECT f.* FROM f) SELECT id FROM a"));
        assert!(all("SELECT DISTINCT * FROM f"));
        assert!(all("SELECT * FROM f UNION SELECT * FROM g"));
        assert!(all("SELECT id FROM f NATURAL JOIN g"));
        assert!(!all("SELECT DISTINCT a * b FROM f"));
    }
    #[test]
    fn yes_and_no_as_the_select_writes_them() {
        let form = |q: &str| names(&[q.into()]).yes_no.get("open").copied();
        assert_eq!(form("SELECT 1 FROM r WHERE open = 't'"), Some(("t", "f")));
        assert_eq!(
            form("SELECT 1 FROM r WHERE r.open IN ('N')"),
            Some(("Y", "N"))
        );
        assert_eq!(
            form("SELECT 1 FROM r WHERE COALESCE(open, 'f') = 't'"),
            Some(("t", "f"))
        );
        assert_eq!(form("SELECT 1 FROM r WHERE open = 1 AND kind = 't'"), None);
    }
    #[test]
    fn the_copy_holds_what_the_selects_name_and_answers_like_the_server() {
        let dir = std::env::temp_dir().join(format!("mirror-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let place = dir.join("server.sqlite");
        let c = rusqlite::Connection::open(&place).unwrap();
        c.execute_batch(
            "CREATE TABLE loan (id INTEGER PRIMARY KEY, out_on DATETIME, reader INT, lost BOOLEAN, fee DECIMAL(9,2));
             CREATE TABLE reader (id INTEGER PRIMARY KEY, name TEXT, secret TEXT);
             CREATE TABLE diary (id INTEGER, words TEXT);
             INSERT INTO reader VALUES (1, 'Ann', 'hash'), (2, 'Bo', 'hash');
             INSERT INTO loan VALUES (1, '2026-07-01 18:30:00', 1, 0, 2.5), (2, '2026-07-02 00:00:00', 2, 1, NULL),
                 (3, '2026-07-03 09:00:00', 2, 0, 1);",
        )
        .unwrap();
        drop(c);
        let on = "FROM loan l JOIN reader r ON r.id = l.reader WHERE date(l.out_on) BETWEEN :from AND :to ORDER BY 1";
        let server = format!("SELECT l.id, date(l.out_on), r.name, l.fee, l.lost {on}");
        let copied = format!("WITH l0 AS (SELECT r.* FROM reader r) SELECT l.id, date(l.out_on), r.name, l.fee, l.lost = 't' {on}");
        let day = NaiveDate::from_ymd_opt(2026, 7, 4).unwrap();
        let note = Note {
            day,
            queries: vec![copied.clone()],
            ..Note::default()
        };
        let open = |p: &Path| source::open(&p.to_string_lossy()).unwrap();
        let mut s = open(&place);
        let n = make(s.as_mut(), &dir, &[], note.clone(), &mut |_| {}).unwrap();
        assert_eq!(n.tables, ["loan", "reader"]);
        assert_eq!(Note::load(&dir).unwrap().file, n.file);
        let mut m = open(&dir.join(&n.file));
        let columns = m.catalog().unwrap();
        assert!(columns.table("reader").unwrap().column("secret").is_none());
        let from = day - chrono::Days::new(3);
        let to = day - chrono::Days::new(2);
        let cells = |t: Table| -> Vec<Vec<String>> {
            let one = |v: &Value| match v {
                Value::Bool(b) => i64::from(*b).to_string(),
                v => format!(
                    "{:?}",
                    v.as_f64().map_or(format!("{v:?}"), |n| n.to_string())
                ),
            };
            let all = t.columns.iter().map(|c| c.cells.iter().map(one).collect());
            all.collect()
        };
        let a = cells(s.select(&server, from, to).unwrap().table);
        let mut b = cells(m.select(&copied, from, to).unwrap().table);
        assert_eq!(a[..4], b[..4]);
        assert_eq!(b.pop().unwrap().len(), 2);
        // The next copy takes the place of the first.
        drop(m);
        let k = make(s.as_mut(), &dir, &[], note.clone(), &mut |_| {}).unwrap();
        assert!(!dir.join(&n.file).exists() && dir.join(&k.file).exists());
        let other = Note {
            queries: vec!["SELECT 1 FROM elsewhere".into()],
            ..note
        };
        let e = make(s.as_mut(), &dir, &[], other, &mut |_| {}).unwrap_err();
        assert!(e.contains("None of the tables"), "{e}");
        assert!(
            dir.join(&k.file).exists(),
            "a failed copy leaves the old one"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// A server that lives on: rows come, change, go and get other dates; after each day the renewed copy holds
    /// what a new one would hold.
    #[test]
    fn a_renewed_copy_equals_a_new_one() {
        let dir = std::env::temp_dir().join(format!("renew-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let place = dir.join("server.sqlite");
        let c = rusqlite::Connection::open(&place).unwrap();
        c.execute_batch(
            "PRAGMA journal_mode=MEMORY; PRAGMA synchronous=OFF;
             CREATE TABLE member (id INTEGER PRIMARY KEY, code TEXT, name TEXT);
             CREATE TABLE loan (id INTEGER PRIMARY KEY, out_on DATE, member INT REFERENCES member(id), state TEXT);
             CREATE TABLE line (loan INT REFERENCES loan(id), no INT, title TEXT, days INT, PRIMARY KEY (loan, no));
             CREATE TABLE visit (id INTEGER PRIMARY KEY, came_at DATETIME, member INT, gate TEXT);
             CREATE INDEX lo ON loan(out_on);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 300) INSERT INTO member SELECT i, 'M' || i || '  ', 'Name ' || i FROM n;
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 52000) INSERT INTO loan SELECT i, date('2025-01-01', '+' || (i * 545 / 52000) || ' days'), i % 300 + 1, 'out' FROM n;
             INSERT INTO line SELECT id, k, 'Book number ' || (id * k % 977), 14 FROM loan, (SELECT 1 AS k UNION SELECT 2) WHERE k = 1 OR id % 5 = 0;
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 51000) INSERT INTO visit SELECT i, datetime('2025-01-01', '+' || (i * 15) || ' minutes'), i % 300 + 1, 'Book number ' || (i % 977) FROM n;",
        )
        .unwrap();
        let day = |t: &str| t.parse::<NaiveDate>().unwrap();
        let last = |t: &str| {
            c.query_row(
                &format!(
                    "SELECT date(max({t})) FROM {}",
                    if t == "out_on" { "loan" } else { "visit" }
                ),
                [],
                |r| r.get::<_, String>(0),
            )
            .unwrap()
        };
        assert_eq!(last("out_on"), "2026-06-30");
        assert_eq!(last("came_at"), "2026-06-16");
        let q = "SELECT l.out_on, m.code, m.name, l.state, x.no, x.title, x.days, v.came_at, v.gate, v.member FROM loan l JOIN line x ON x.loan = l.id JOIN member m ON m.id = l.member JOIN visit v ON v.id = l.id";
        let region = Region {
            fields: vec![
                Field {
                    heading: "DATE".into(),
                    ..Field::default()
                },
                Field {
                    heading: "TITLE".into(),
                    ..Field::default()
                },
            ],
            rows: (0..500)
                .map(|i| Record {
                    cells: vec![
                        Cell {
                            value: Value::Date(day("2025-02-01") + chrono::Days::new(i)),
                            ..Cell::default()
                        },
                        Cell {
                            value: Value::text(format!("Book number {i}")),
                            ..Cell::default()
                        },
                    ],
                    ..Record::default()
                })
                .collect(),
            ..Region::default()
        };
        let note = |d: &str| Note {
            day: day(d),
            at: Utc::now(),
            queries: vec![q.into()],
            ..Note::default()
        };
        let open = |p: &Path| source::open(&p.to_string_lossy()).unwrap();
        let all = |f: &str| {
            let c = rusqlite::Connection::open(dir.join(f)).unwrap();
            ["member", "loan", "line", "visit"].map(|t| {
                let mut s = c
                    .prepare(&format!("SELECT * FROM {t} ORDER BY 1, 2"))
                    .unwrap();
                let n = s.column_count();
                let rows = s
                    .query_map([], |r| {
                        (0..n)
                            .map(|i| r.get(i))
                            .collect::<rusqlite::Result<Vec<Lite>>>()
                    })
                    .unwrap();
                rows.map(Result::unwrap).collect::<Vec<_>>()
            })
        };
        let mut s = open(&place);
        let regions = [region];
        let first = make(s.as_mut(), &dir, &regions, note("2026-06-30"), &mut |_| {}).unwrap();
        let how = |t: &str| {
            first
                .plan
                .as_ref()
                .unwrap()
                .steps
                .iter()
                .find(|x| x.table == t)
                .unwrap()
                .how
                .clone()
        };
        assert!(matches!(how("loan"), How::Days { .. }), "{:?}", how("loan"));
        assert!(
            matches!(how("line"), How::LinesOf { .. }),
            "{:?}",
            how("line")
        );
        assert!(
            matches!(how("visit"), How::Keys { .. }),
            "{:?}",
            how("visit")
        );
        assert!(first.read > 150_000);
        c.execute_batch(
            "INSERT INTO loan VALUES (52001, '2026-07-01', 7, 'out'), (52002, '2026-06-20', 8, 'out'), (52003, '2026-07-02', 9, 'out');
             INSERT INTO line VALUES (52001, 1, 'New', 14), (52002, 1, 'Late', 14), (52002, 2, 'Late too', 7);
             UPDATE loan SET state = 'back' WHERE id IN (51000, 51990);
             UPDATE loan SET out_on = '2026-01-05' WHERE id = 51500;
             UPDATE loan SET out_on = '2026-06-29' WHERE id = 30000;
             DELETE FROM line WHERE loan IN (51600, 51700) AND no = 2;
             DELETE FROM line WHERE loan = 51601; DELETE FROM loan WHERE id = 51601;
             UPDATE line SET days = 99 WHERE loan = 51800;
             UPDATE member SET name = 'Other' WHERE id = 5;
             INSERT INTO visit VALUES (51001, '2026-07-01 09:00:00', 3, 'south'); DELETE FROM visit WHERE id = 50990;",
        )
        .unwrap();
        let second = renew(s.as_mut(), &dir, &first, note("2026-07-02"), &mut |_| {})
            .unwrap()
            .unwrap();
        assert!(second.read < 20_000, "read {} rows", second.read);
        let mine = all(&second.file);
        assert_eq!(
            second.rows,
            mine.iter().map(|t| t.len() as u64).sum::<u64>()
        );
        assert_eq!(second.whole, first.whole);
        let new = make(s.as_mut(), &dir, &regions, note("2026-07-02"), &mut |_| {}).unwrap();
        for (a, b) in mine.iter().zip(&all(&new.file)) {
            assert_eq!(a.len(), b.len());
            assert!(a == b, "{:?}", a.iter().zip(b).find(|(a, b)| a != b));
        }
        // A new column asks for a whole copy.
        c.execute_batch("ALTER TABLE loan ADD COLUMN shelf TEXT")
            .unwrap();
        let none = renew(
            open(&place).as_mut(),
            &dir,
            &new,
            note("2026-07-03"),
            &mut |_| {},
        )
        .unwrap();
        assert!(none.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn yes_and_no_kept_as_numbers() {
        let column = |n: &str| Column {
            name: n.into(),
            kind: Kind::Int,
            cells: vec![Value::Int(1), Value::Int(0), Value::Null],
            ..Column::default()
        };
        let t = Table {
            name: "r".into(),
            rows: 3,
            columns: vec![column("open"), column("n")],
        };
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE r (open, n)").unwrap();
        let mut said = names(&["SELECT COALESCE(n, 'N') FROM r WHERE open = 'Y'".into()]);
        said.flags.insert("open".into());
        put(&c, "r", &t, &said, |_| true).unwrap();
        let q = "SELECT group_concat(COALESCE(open, '-')), group_concat(COALESCE(n, '-')) FROM r";
        let got: (String, String) = c.query_row(q, [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(got, ("Y,N,-".into(), "1,0,-".into()));
    }
    #[test]
    fn spaces_at_the_end_of_a_code() {
        let spaces = |q: &str| names(&[q.into()]).spaces;
        assert!(!spaces("SELECT a || ' ' || b FROM t WHERE code = 'A1'"));
        assert!(!spaces("SELECT a FROM t WHERE x = ' '"));
        assert!(spaces("SELECT a FROM t WHERE code = 'A1  '"));
        assert!(spaces("SELECT a FROM t WHERE code IN ('B2', 'A1 ')"));
        assert_eq!(cell(&Value::text("A1  "), false), Lite::Text("A1".into()));
        assert_eq!(cell(&Value::text("A1  "), true), Lite::Text("A1  ".into()));
    }
    #[test]
    fn quiet_hours_may_pass_midnight() {
        let t = |h| NaiveTime::from_hms_opt(h, 0, 0).unwrap();
        let day = Quiet {
            from: t(9),
            to: t(18),
        };
        assert!(day.holds(t(9)) && day.holds(t(17)) && !day.holds(t(18)) && !day.holds(t(3)));
        let night = Quiet {
            from: t(22),
            to: t(6),
        };
        assert!(night.holds(t(23)) && night.holds(t(5)) && !night.holds(t(6)));
    }
}
