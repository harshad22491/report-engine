//! Which part of a big database to copy, so that rules can be found in it without troubling anybody.
//!
//! Planning asks only cheap questions: the system views, a few rows from either end of an index, and
//! lookups by key. Small tables are copied whole. A big one is copied when values from the workbooks
//! appear in it, and then only for the dates needed: through an index on the date, or through the key
//! when keys grow with time. Lines are fetched by their headers, and headers that a copied row points
//! to are fetched too, so nothing hangs in the air. Whatever would make the server read a big table
//! from end to end is marked `heavy` and is never run without a yes.
use crate::convert::iso;
use crate::reader::is_binary;
use crate::{Catalog, Dialect, Error, Filter, Limits, Read, Result, Rows, Source, TableInfo};
use chrono::{Days, NaiveDate};
use model::{Database, Kind, Link, Region, Table, Value};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// What the workbooks tell about the part that is needed.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Hints {
    /// First and last date in the workbooks.
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// Values as staff wrote them: codes, names, amounts.
    pub values: Vec<Value>,
    /// How much memory the copy may take. 0: 2 GB.
    pub budget_bytes: usize,
}
impl Hints {
    pub fn from_regions(regions: &[Region]) -> Hints {
        let mut dates = Vec::new();
        let mut seen = HashSet::new();
        let mut per_field: Vec<Vec<Value>> = Vec::new();
        for r in regions {
            for (c, _) in r.fields.iter().enumerate() {
                let mut mine = Vec::new();
                for row in &r.rows {
                    let Some(cell) = row.cells.get(c) else {
                        continue;
                    };
                    if let Some(d) = cell.value.as_date() {
                        dates.push(d);
                    } else if !cell.formula {
                        if let Some(k) = telling(&cell.value) {
                            if seen.insert(k) {
                                mine.push(cell.value.clone());
                            }
                        }
                    }
                }
                // from all over the column, not only its first days
                let step = (mine.len() / 200).max(1);
                per_field.push(mine.into_iter().step_by(step).collect());
            }
        }
        dates.sort();
        // one date in a hundred may be a slip of the finger
        let edge = dates.len() / 100;
        Hints {
            from: dates.get(edge).copied(),
            to: dates
                .len()
                .checked_sub(edge + 1)
                .and_then(|i| dates.get(i))
                .copied(),
            values: per_field.into_iter().flatten().take(20_000).collect(),
            budget_bytes: 0,
        }
    }
}
/// A value by which a table can be recognised, in one spelling. `Y`, `12` and `Pcs` are everywhere.
fn telling(v: &Value) -> Option<String> {
    match v {
        Value::Text(t) => {
            let t = t.trim().to_uppercase();
            let digits = t.chars().filter(|c| c.is_ascii_digit()).count();
            let long = t.chars().count();
            (long >= 4 || long == 3 && digits > 0).then_some(t)
        }
        Value::Int(i) if i.abs() >= 1000 => Some(i.to_string()),
        Value::Num(n) if n.fract() != 0.0 && n.abs() >= 10.0 || n.abs() >= 1000.0 => {
            Some(n.to_string())
        }
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum How {
    Whole,
    /// Rows whose date lies in the window.
    Days {
        column: String,
        from: NaiveDate,
        to: NaiveDate,
    },
    /// Keys grow with time: the keys of that window.
    Keys {
        column: String,
        from: i64,
        to: i64,
    },
    /// The lines of the copied rows of another table.
    LinesOf {
        link: Link,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Step {
    pub table: String,
    pub how: How,
    /// Pictures, long texts and columns that are always empty stay behind.
    pub left_out: Vec<String>,
    pub rows: u64,
    pub bytes: u64,
    pub seconds: f64,
    /// The server must read the whole big table for this: only with a yes.
    pub heavy: bool,
    /// For people: why this table, and why this way.
    pub why: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// Tables that stay behind, and why.
    pub skipped: Vec<(String, String)>,
    /// Declared links, and those found by looking.
    pub links: Vec<Link>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub rows: u64,
    pub bytes: u64,
    pub seconds: f64,
    pub budget_bytes: usize,
}
impl Plan {
    pub fn heavy(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(|s| s.heavy)
    }
}

/// Where the work stands. The callback returns false to stop.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Progress {
    pub doing: String,
    pub done: usize,
    pub of: usize,
    pub rows: u64,
    pub bytes: u64,
    pub seconds: f64,
    /// Seconds still to go, as far as known.
    pub left: Option<f64>,
}

pub(crate) const EMPTY: &str = "it is empty";
/// Up to here a table is copied whole without a second thought.
const SMALL_ROWS: u64 = 50_000;
const SMALL_BYTES: u64 = 64 << 20;
/// A scan of more than this is felt on an old office server.
const HEAVY_ROWS: u64 = 1_000_000;
const HEAVY_BYTES: u64 = 512 << 20;
const SAMPLE: usize = 200;
/// Rows entered late, and the days before the first report date that a report may look back on.
pub(crate) const BEFORE: u64 = 35;
const AFTER: u64 = 15;

struct Seen {
    /// First rows, last rows by the key, rows of the window.
    rows: Vec<Rows>,
    hits: HashSet<usize>,
    /// Whether one of them says something: a text, an amount. Whole numbers from 1 up are in every
    /// table that numbers its rows, so an order number met in a row number proves nothing.
    sure: bool,
    per_row: f64,
}
/// A table too big to copy without thinking.
struct Big {
    t: TableInfo,
    columns: Vec<String>,
    seen: Seen,
    rows: u64,
    /// The date that moves with time: column, first and last seen.
    date: Option<(String, NaiveDate, NaiveDate)>,
}
struct Looker<'a> {
    s: &'a mut dyn Source,
    known: HashMap<String, usize>,
    /// Cells read and the time they took: the speed of this server on this line.
    cells: f64,
    clock: f64,
}
impl Looker<'_> {
    fn read(&mut self, r: &Read) -> Result<Rows> {
        let rows = self.s.read(r)?;
        self.cells += (rows.table.rows * rows.table.columns.len()) as f64;
        self.clock += rows.seconds;
        Ok(rows)
    }
    fn look(&mut self, t: &TableInfo, columns: &[String]) -> Result<Seen> {
        let base = Read {
            table: t.name.clone(),
            columns: columns.to_vec(),
            limit: Some(SAMPLE),
            ..Read::default()
        };
        let mut rows = vec![self.read(&base)?];
        if let Some(k) = t.indexes.first().and_then(|i| i.first()) {
            if rows[0].table.rows == SAMPLE && columns.contains(k) {
                rows.push(self.read(&Read {
                    newest_by: Some(k.clone()),
                    ..base
                })?);
            }
        }
        let n: usize = rows.iter().map(|r| r.table.rows).sum();
        let b: usize = rows.iter().map(|r| r.bytes).sum();
        let mut s = Seen {
            rows,
            hits: HashSet::new(),
            sure: false,
            per_row: b as f64 / n.max(1) as f64,
        };
        self.mark(t, &mut s);
        Ok(s)
    }
    fn mark(&self, t: &TableInfo, s: &mut Seen) {
        let own = key(t);
        for r in &s.rows {
            for c in &r.table.columns {
                let number = c.kind == Kind::Int && own == [c.name.clone()];
                for v in &c.cells {
                    if let Some(h) = telling(v).and_then(|k| self.known.get(&k)) {
                        s.hits.insert(*h);
                        s.sure |= !number;
                    }
                }
            }
        }
    }
}

fn whole(t: &TableInfo) -> bool {
    t.rows.is_some_and(|n| n <= SMALL_ROWS) && t.bytes.unwrap_or(0) <= SMALL_BYTES
}
fn plain(n: &str) -> String {
    n.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
pub(crate) fn leads(t: &TableInfo, column: &str) -> bool {
    t.indexes
        .iter()
        .any(|i| i.first().is_some_and(|c| c.eq_ignore_ascii_case(column)))
}
fn key(t: &TableInfo) -> Vec<String> {
    t.columns
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| c.name.clone())
        .collect()
}
/// A date in a cell, also `20260701` in a number.
fn date_in(v: &Value) -> Option<NaiveDate> {
    match v {
        Value::Int(i) if (19_000_101..=21_001_231).contains(i) => NaiveDate::from_ymd_opt(
            (i / 10_000) as i32,
            (i / 100 % 100) as u32,
            (i % 100) as u32,
        ),
        Value::Text(t) if t.trim().len() >= 10 => iso(t).map(|d| d.date()),
        v => v.as_date(),
    }
}
/// How a column's dates are written, so that the filter speaks the same way.
pub(crate) fn days(t: &TableInfo, column: &str, from: NaiveDate, to: NaiveDate) -> Filter {
    match t.column(column).map(|c| c.kind) {
        Some(Kind::Text) => Filter::Range {
            column: column.into(),
            from: Value::text(from.to_string()),
            to: Value::text(format!("{to}~")),
        },
        _ => Filter::Days {
            column: column.into(),
            from,
            to,
        },
    }
}

/// The columns that carry a date and move on as rows are added, best first: (column, first, last date seen).
fn moving(
    t: &TableInfo,
    s: &Seen,
    window: (NaiveDate, NaiveDate),
) -> Vec<(String, NaiveDate, NaiveDate)> {
    let mut out = Vec::new();
    for (c, col) in s.rows[0].table.columns.iter().enumerate() {
        let part = |r: &Rows| -> (Vec<NaiveDate>, usize, usize) {
            let cells = &r.table.columns[c].cells;
            let mut d: Vec<NaiveDate> = cells.iter().filter_map(date_in).collect();
            d.sort();
            (
                d,
                cells.iter().filter(|v| !v.is_blank()).count(),
                cells.len(),
            )
        };
        let (a, a_full, a_all) = part(&s.rows[0]);
        let (b, b_full, b_all) = s.rows.get(1).map_or((vec![], 0, 0), part);
        let (n, full, all) = (a.len() + b.len(), a_full + b_full, a_all + b_all);
        // dates, and nearly always there
        if n * 10 < full * 9 || full * 10 < all * 9 || n == 0 {
            continue;
        }
        let mid = |v: &Vec<NaiveDate>| v.get(v.len() / 2).copied();
        let (first, last) = (mid(&a).or(mid(&b)).unwrap(), mid(&b).or(mid(&a)).unwrap());
        let mut score = 0.0;
        if last > first {
            score += 3.0;
        }
        // a birthday or a due date years ahead is not when things happen
        let far = |d: &&NaiveDate| {
            **d > window.1 + Days::new(400) || **d < window.0 - Days::new(365 * 40)
        };
        score -= 4.0 * a.iter().chain(&b).filter(far).count() as f64 / n as f64;
        let spread = |v: &Vec<NaiveDate>| {
            v.last()
                .zip(v.first())
                .map_or(0, |(x, y)| (*x - *y).num_days())
        };
        score -= (spread(&a).max(spread(&b)) as f64 / 400.0).min(2.0);
        if leads(t, &col.name) {
            score += 1.5;
        }
        if score > 0.0 || s.rows.len() == 1 {
            let lo = a.iter().chain(&b).min().unwrap();
            let hi = a.iter().chain(&b).max().unwrap();
            out.push((score, c, col.name.clone(), *lo, *hi));
        }
    }
    out.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
    out.into_iter().map(|x| (x.2, x.3, x.4)).collect()
}

impl Big {
    /// The other table's key is a part of this one's: order 7 -> order 7, line 2.
    fn inside(&self, x: &Link) -> bool {
        let key = key(&self.t);
        x.from_table == self.t.name
            && x.from_columns.iter().all(|c| key.contains(c))
            && key.len() > x.from_columns.len()
    }
    /// Whether the rows belong to one header row each, so that a header is only complete with them.
    /// `dated`: tables that are cut by a date; the others are copied whole and make poor headers.
    fn line_of(&self, x: &Link, dated: &HashSet<String>) -> bool {
        x.from_table == self.t.name
            && x.to_table != self.t.name
            && dated.contains(&x.to_table)
            && (self.inside(x) || self.date.is_none())
    }
    /// Columns that would only cost memory: files, long prose, and what was empty in every row seen.
    fn useless(&self, links: &[Link]) -> Vec<String> {
        let mut keep: HashSet<&str> = self.date.iter().map(|d| d.0.as_str()).collect();
        for x in links {
            if x.from_table == self.t.name {
                keep.extend(x.from_columns.iter().map(|c| c.as_str()));
            }
            if x.to_table == self.t.name {
                keep.extend(x.to_columns.iter().map(|c| c.as_str()));
            }
        }
        let mut out = Vec::new();
        for (i, c) in self.t.columns.iter().enumerate() {
            if c.primary_key || keep.contains(c.name.as_str()) {
                continue;
            }
            let cells = || {
                self.seen
                    .rows
                    .iter()
                    .flat_map(|r| &r.table.columns[i].cells)
            };
            let empty = cells().count() >= SAMPLE && cells().all(|v| v.is_blank());
            let texts = || {
                cells().filter_map(|v| {
                    if let Value::Text(t) = v {
                        Some(t.len())
                    } else {
                        None
                    }
                })
            };
            let prose = texts().sum::<usize>() > 300 * texts().count().max(1);
            if is_binary(&c.declared) || empty || prose {
                out.push(c.name.clone());
            }
        }
        out
    }
}

/// One spelling for a key, whatever the two sides store it as.
pub(crate) fn spell(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::Text(t) => {
            let t = t.trim();
            (!t.is_empty()).then(|| t.to_uppercase())
        }
        Value::Int(i) => Some(i.to_string()),
        Value::Num(n) => Some(n.to_string()),
        v => v.as_date().map(|d| d.to_string()),
    }
}
pub(crate) fn tuples(t: &Table, columns: &[String]) -> Vec<Option<Vec<String>>> {
    let at: Vec<Option<&model::Column>> = columns
        .iter()
        .map(|c| t.columns.iter().find(|x| x.name.eq_ignore_ascii_case(c)))
        .collect();
    (0..t.rows)
        .map(|r| at.iter().map(|c| spell(&c.as_ref()?.cells[r])).collect())
        .collect()
}

/// Links from one big table to the others: columns named like the other's key, or numbers that run
/// along with it, and then proven by looking the keys up.
fn links_from(l: &mut Looker, b: &Big, all: &[Big], declared: &[Link]) -> Result<Vec<Link>> {
    let mut out = Vec::new();
    for p in all {
        let to = key(&p.t);
        if p.t.name == b.t.name
            || to.is_empty()
            || declared
                .iter()
                .any(|x| x.from_table == b.t.name && x.to_table == p.t.name)
        {
            continue;
        }
        let same: Option<Vec<String>> = to
            .iter()
            .map(|k| {
                b.t.columns
                    .iter()
                    .find(|c| plain(&c.name) == plain(k))
                    .map(|c| c.name.clone())
            })
            .collect();
        let mut tries: Vec<Vec<String>> = same.into_iter().collect();
        if let [one] = to.as_slice() {
            let kind = p.t.column(one).map(|c| c.kind);
            for i in &b.t.indexes {
                let Some(c) = i.first().and_then(|c| b.t.column(c)) else {
                    continue;
                };
                if Some(c.kind) != kind
                    || tries.iter().any(|t| t[0] == c.name)
                    || key(&b.t) == [c.name.clone()]
                {
                    continue;
                }
                let named =
                    plain(&c.name).contains(&plain(&p.t.table)) && plain(&p.t.table).len() > 2;
                // numbers from 1 up are in every table: the highest must also agree
                let top = |x: &Big, n: &str| {
                    let r = x.seen.rows.get(1)?;
                    let c = r.table.columns.iter().find(|c| c.name == n)?;
                    c.cells
                        .iter()
                        .filter_map(|v| v.as_f64())
                        .max_by(f64::total_cmp)
                };
                let along = match (top(b, &c.name), top(p, one)) {
                    (Some(x), Some(y)) if kind == Some(Kind::Int) => {
                        (x - y).abs() <= y.abs() * 0.02
                    }
                    _ => kind == Some(Kind::Text),
                };
                if named || along {
                    tries.push(vec![c.name.clone()]);
                }
            }
        }
        for from in tries {
            let mut want: Vec<Vec<String>> = Vec::new();
            let mut lists: Vec<Vec<Value>> = vec![vec![]; from.len()];
            for r in &b.seen.rows {
                let step = (r.table.rows / 15).max(1);
                for (i, k) in tuples(&r.table, &from)
                    .into_iter()
                    .enumerate()
                    .step_by(step)
                {
                    let Some(k) = k.filter(|k| !want.contains(k)) else {
                        continue;
                    };
                    for (list, c) in lists.iter_mut().zip(&from) {
                        let c = r.table.columns.iter().find(|x| x.name == *c).unwrap();
                        list.push(c.cells[i].clone());
                    }
                    want.push(k);
                }
            }
            if want.len() < 5 {
                continue;
            }
            let parts = to.iter().zip(lists).map(|(c, values)| Filter::In {
                column: c.clone(),
                values: distinct(values),
            });
            let Ok(r) = l.read(&Read {
                table: p.t.name.clone(),
                columns: to.clone(),
                filter: Filter::And(parts.collect()),
                limit: Some(2000),
                ..Read::default()
            }) else {
                continue;
            };
            let have: HashSet<Vec<String>> = tuples(&r.table, &to).into_iter().flatten().collect();
            let hit = want.iter().filter(|w| have.contains(*w)).count();
            if hit * 10 >= want.len() * 8 {
                out.push(Link {
                    from_table: b.t.name.clone(),
                    from_columns: from,
                    to_table: p.t.name.clone(),
                    to_columns: to.clone(),
                });
                break;
            }
        }
    }
    Ok(out)
}
pub(crate) fn distinct(values: Vec<Value>) -> Vec<Value> {
    let mut seen = HashSet::new();
    values
        .into_iter()
        .filter(|v| spell(v).is_some_and(|k| seen.insert(k)))
        .collect()
}

/// `AB-1041` -> `A-9`: what a code looks like.
fn shape(s: &str) -> String {
    let mut o = String::new();
    for c in s.trim().chars() {
        let k = match c {
            c if c.is_ascii_digit() => '9',
            c if c.is_alphabetic() => 'A',
            c => c,
        };
        if !o.ends_with(k) {
            o.push(k);
        }
    }
    o
}
/// Look values from the workbooks up through the table's indexes: a cheap question at any size.
fn probe(l: &mut Looker, b: &mut Big, hints: &Hints) {
    let mut done = HashSet::new();
    for i in b.t.indexes.iter().take(8) {
        let Some(c) = i.first().and_then(|c| b.t.column(c)) else {
            continue;
        };
        if !matches!(c.kind, Kind::Text | Kind::Int)
            || !done.insert(c.name.clone())
            || done.len() > 4
        {
            continue;
        }
        let at = b.t.columns.iter().position(|x| x.name == c.name).unwrap();
        let shapes: HashSet<String> = b
            .seen
            .rows
            .iter()
            .flat_map(|r| &r.table.columns[at].cells)
            .filter_map(spell)
            .map(|k| shape(&k))
            .collect();
        let alike = hints
            .values
            .iter()
            .filter(|v| telling(v).is_some_and(|k| shapes.contains(&shape(&k))));
        let mut values: Vec<Value> = alike.cloned().collect();
        let step = (values.len() / 100).max(1);
        values = values.into_iter().step_by(step).take(100).collect();
        if values.is_empty() {
            continue;
        }
        let r = l.read(&Read {
            table: b.t.name.clone(),
            columns: b.columns.clone(),
            filter: Filter::In {
                column: c.name.clone(),
                values,
            },
            limit: Some(SAMPLE),
            ..Read::default()
        });
        b.seen.rows.extend(r.ok());
    }
    l.mark(&b.t, &mut b.seen);
}

/// The keys of a stretch of time, when a whole-number key grows with the date. Found by halving, some
/// fifty lookups of a few rows each.
fn by_key(
    l: &mut Looker,
    t: &TableInfo,
    date: &str,
    window: (NaiveDate, NaiveDate),
) -> Result<Option<(String, i64, i64)>> {
    for i in &t.indexes {
        let Some(c) = i
            .first()
            .and_then(|c| t.column(c))
            .filter(|c| c.kind == Kind::Int)
        else {
            continue;
        };
        let k = c.name.clone();
        let base = Read {
            table: t.name.clone(),
            columns: vec![k.clone(), date.to_string()],
            limit: Some(25),
            ..Read::default()
        };
        // the middle date of the rows from key x on
        let mut at = |r: Read| -> Option<(i64, NaiveDate)> {
            let r = l.read(&r).ok()?.table;
            let key = r.columns[0].cells.first()?.as_f64()? as i64;
            let mut d: Vec<NaiveDate> = r.columns[1].cells.iter().filter_map(date_in).collect();
            d.sort();
            Some((key, *d.get(d.len() / 2)?))
        };
        let ends = (
            at(Read {
                first_by: Some(k.clone()),
                ..base.clone()
            }),
            at(Read {
                newest_by: Some(k.clone()),
                ..base.clone()
            }),
        );
        let (Some(a), Some(z)) = ends else { continue };
        if z.0 <= a.0 || z.1 <= a.1 {
            continue;
        }
        let mut from = |x: i64| {
            at(Read {
                first_by: Some(k.clone()),
                filter: Filter::Range {
                    column: k.clone(),
                    from: Value::Int(x),
                    to: Value::Int(z.0),
                },
                ..base.clone()
            })
        };
        // does it really grow? sixteen steps, each not much before the one ahead of it
        let mut last = a.1;
        let mut wrong = 0;
        for n in 1..16 {
            let x = a.0 + ((z.0 - a.0) as i128 * n / 16) as i64;
            if let Some((_, d)) = from(x) {
                wrong += (d + Days::new(20) < last) as usize;
                last = last.max(d);
            }
        }
        if wrong > 0 {
            continue;
        }
        let mut find = |day: NaiveDate| {
            let (mut lo, mut hi) = (a.0, z.0);
            while hi - lo > ((z.0 - a.0) / 2000).max(50) {
                let mid = lo + (hi - lo) / 2;
                match from(mid) {
                    Some((_, d)) if d < day => lo = mid,
                    _ => hi = mid,
                }
            }
            (lo, hi)
        };
        let first = if window.0 <= a.1 {
            a.0
        } else {
            find(window.0).0
        };
        let end = if window.1 >= z.1 {
            z.0
        } else {
            find(window.1).1
        };
        return Ok(Some((k, first, end)));
    }
    Ok(None)
}

/// Make the plan fit the memory: first fewer months, then fewer tables.
fn fit(p: &mut Plan) {
    let budget = p.budget_bytes as f64 * 0.9;
    let sum = |p: &Plan| p.steps.iter().map(|s| s.bytes as f64).sum::<f64>();
    let all = sum(p);
    if all <= budget {
        return;
    }
    let fixed: f64 = p
        .steps
        .iter()
        .filter(|s| s.how == How::Whole)
        .map(|s| s.bytes as f64)
        .sum();
    if let (Some(from), Some(to)) = (p.from, p.to) {
        let span = (to - from).num_days() as f64;
        // the latest months say most; under three there is no rule to be found
        let part = ((budget - fixed) / (all - fixed)).max((92.0 / span).min(1.0));
        if part < 1.0 {
            let start = to - Days::new((span * part) as u64);
            for s in p.steps.iter_mut().filter(|s| s.how != How::Whole) {
                match &mut s.how {
                    How::Days { from, .. } => *from = start,
                    How::Keys { from, to, .. } => {
                        *from = *to - ((*to - *from) as f64 * part) as i64
                    }
                    _ => {}
                }
                s.rows = (s.rows as f64 * part) as u64;
                s.bytes = (s.bytes as f64 * part) as u64;
                s.seconds *= part;
                s.why += "; the latest months only, to fit the memory";
            }
            p.from = Some(start);
        }
    }
    while sum(p) > budget {
        // the biggest one that nothing else hangs on
        let needed: HashSet<String> = p
            .steps
            .iter()
            .filter_map(|s| {
                if let How::LinesOf { link } = &s.how {
                    Some(link.to_table.clone())
                } else {
                    None
                }
            })
            .collect();
        let i = (0..p.steps.len())
            .filter(|i| !needed.contains(&p.steps[*i].table))
            .max_by_key(|i| p.steps[*i].bytes);
        let Some(i) = i else { break };
        let s = p.steps.remove(i);
        p.skipped.push((
            s.table,
            format!("{} MB do not fit the memory", s.bytes >> 20),
        ));
    }
}

/// Look at the database and decide. Asks only cheap questions; `tell` may stop it.
pub fn plan_copy(
    s: &mut dyn Source,
    cat: &Catalog,
    hints: &Hints,
    tell: &mut dyn FnMut(&Progress) -> bool,
) -> Result<Plan> {
    let started = Instant::now();
    let before = *s.limits();
    *s.limits() = Limits {
        seconds: before.seconds.min(15),
        ..before
    };
    let r = decide(s, cat, hints, tell, started);
    *s.limits() = before;
    r
}
fn decide(
    s: &mut dyn Source,
    cat: &Catalog,
    hints: &Hints,
    tell: &mut dyn FnMut(&Progress) -> bool,
    started: Instant,
) -> Result<Plan> {
    let local = s.dialect() == Dialect::Sqlite;
    let mut plan = Plan {
        links: cat.links.clone(),
        budget_bytes: if hints.budget_bytes == 0 {
            2 << 30
        } else {
            hints.budget_bytes
        },
        ..Plan::default()
    };
    if let (Some(a), Some(b)) = (hints.from, hints.to) {
        plan.from = Some(a - Days::new(BEFORE));
        plan.to = Some(b + Days::new(AFTER));
    }
    let mut known = HashMap::new();
    for (i, v) in hints.values.iter().enumerate() {
        if let Some(k) = telling(v) {
            known.entry(k).or_insert(i);
        }
    }
    let mut l = Looker {
        s,
        known,
        cells: 0.0,
        clock: 0.0,
    };
    let tables: Vec<&TableInfo> = cat
        .tables
        .iter()
        .filter(|t| !t.view && !t.columns.is_empty())
        .collect();
    let mut big: Vec<Big> = Vec::new();

    for (n, t) in tables.iter().enumerate() {
        let go = tell(&Progress {
            doing: format!("looking at {}", t.name),
            done: n,
            of: tables.len(),
            seconds: started.elapsed().as_secs_f64(),
            ..Progress::default()
        });
        if !go {
            return Err(Error::Stopped);
        }
        let mut t = (*t).clone();
        if t.rows.is_none() {
            // no statistics: read one column up to the size where it matters
            let one = Read {
                table: t.name.clone(),
                columns: vec![t.columns[0].name.clone()],
                limit: Some(SMALL_ROWS as usize + 1),
                ..Read::default()
            };
            match l.read(&one) {
                Ok(r) if r.table.rows as u64 <= SMALL_ROWS => t.rows = Some(r.table.rows as u64),
                Ok(_) => {}
                Err(e) => {
                    plan.skipped.push((t.name, e.to_string()));
                    continue;
                }
            }
        }
        if t.rows == Some(0) {
            plan.skipped.push((t.name, EMPTY.into()));
            continue;
        }
        let columns: Vec<String> = t.columns.iter().map(|c| c.name.clone()).collect();
        let rows = t.rows.unwrap_or(HEAVY_ROWS * 10);
        if whole(&t) {
            plan.steps.push(Step {
                table: t.name.clone(),
                how: How::Whole,
                left_out: vec![],
                rows,
                bytes: rows
                    * t.columns
                        .iter()
                        .map(|c| if c.kind == Kind::Text { 60 } else { 24 })
                        .sum::<u64>(),
                seconds: 0.0,
                heavy: false,
                why: "small, copied whole".into(),
            });
            continue;
        }
        match l.look(&t, &columns) {
            Ok(seen) => big.push(Big {
                t,
                columns,
                seen,
                rows,
                date: None,
            }),
            Err(e @ (Error::Stopped | Error::Login(_) | Error::Open(_))) => return Err(e),
            Err(e) => plan.skipped.push((t.name, e.to_string())),
        }
    }

    // links nobody declared, between big tables: lines and their headers, movements and their orders
    let mut found = Vec::new();
    for b in &big {
        found.extend(links_from(&mut l, b, &big, &plan.links)?);
    }
    plan.links.extend(found);

    // a big table matters when something from the workbooks is in it
    let window = (
        plan.from.unwrap_or(NaiveDate::MIN),
        plan.to.unwrap_or(NaiveDate::MAX),
    );
    for b in &mut big {
        if let Some((from, to)) = hints.from.zip(hints.to) {
            let mut dates = moving(&b.t, &b.seen, window);
            // an index on a date that also moves is worth more than the best looking date
            let i = dates.iter().position(|d| leads(&b.t, &d.0)).unwrap_or(0);
            if i < dates.len() {
                b.date = Some(dates.swap_remove(i));
            }
            if let Some(d) = b.date.as_ref().filter(|d| leads(&b.t, &d.0)) {
                // rows from the very days of the workbooks
                let span = (to - from).num_days().max(0) as u64;
                for part in [1, 2, 3] {
                    let day = from + Days::new(span * part / 4);
                    let r = l.read(&Read {
                        table: b.t.name.clone(),
                        columns: b.columns.clone(),
                        filter: days(&b.t, &d.0, day, day + Days::new(1)),
                        limit: Some(SAMPLE),
                        ..Read::default()
                    });
                    b.seen.rows.extend(r.ok());
                }
                l.mark(&b.t, &mut b.seen);
            }
        }
        if b.seen.hits.len() < 3 || !b.seen.sure {
            probe(&mut l, b, hints);
        }
    }
    let direct: HashSet<String> = big
        .iter()
        .filter(|b| hints.values.is_empty() || b.seen.sure)
        .map(|b| b.t.name.clone())
        .collect();
    // and so do the tables its rows point at, and the lines of a header that matters
    let dated: HashSet<String> = big
        .iter()
        .filter(|b| b.date.is_some())
        .map(|b| b.t.name.clone())
        .collect();
    let mut matters = direct.clone();
    for _ in 0..3 {
        for x in &plan.links {
            if matters.contains(&x.from_table) {
                matters.insert(x.to_table.clone());
            }
            if matters.contains(&x.to_table) && big.iter().any(|b| b.line_of(x, &dated)) {
                matters.insert(x.from_table.clone());
            }
        }
    }

    // how fast rows come: one bigger bite, since small ones only show how fast it answers
    if let Some(b) = big.iter().max_by_key(|b| b.rows) {
        (l.cells, l.clock) = (0.0, 0.0);
        let bite = Read {
            table: b.t.name.clone(),
            columns: b.columns.clone(),
            limit: Some(10_000),
            ..Read::default()
        };
        let _ = l.read(&bite);
    }
    let speed = (l.cells / l.clock.max(0.001)).clamp(50_000.0, 5_000_000.0);
    for s in &mut plan.steps {
        let wide = cat.table(&s.table).map_or(10, |t| t.columns.len());
        s.seconds = 0.01 + s.rows as f64 * wide as f64 / speed;
    }
    let small = std::mem::take(&mut plan.steps); // last, so that a full memory costs the least
    let mut later = Vec::new();
    for b in &big {
        let (t, rows) = (&b.t, b.rows);
        if !matters.contains(&t.name) {
            let why = format!(
                "{} rows, and nothing from the workbooks was found in it",
                count(rows)
            );
            plan.skipped.push((t.name.clone(), why));
            continue;
        }
        let left_out = b.useless(&plan.links);
        let kept = b.columns.len() - left_out.len();
        let mut step = Step {
            table: t.name.clone(),
            how: How::Whole,
            left_out,
            rows,
            bytes: 0,
            seconds: 0.0,
            heavy: false,
            why: if direct.contains(&t.name) {
                format!(
                    "{} values from the workbooks were seen in it",
                    b.seen.hits.len()
                )
            } else {
                "it belongs to a table that matters".into()
            },
        };
        let mut above: Vec<(&Link, u64)> = plan
            .links
            .iter()
            .filter(|x| matters.contains(&x.to_table) && b.line_of(x, &dated))
            .filter_map(|x| Some((x, big.iter().find(|p| p.t.name == x.to_table)?.rows)))
            .collect();
        // the header is the one whose key is part of the line's own
        above.sort_by_key(|x| !b.inside(x.0));
        let above = above.first().copied();
        // `scan`: the server has to read the table from end to end
        let mut scan = true;
        // rows of this table for one header
        let mut each = 1.0;
        if let Some((x, headers)) = above {
            each = rows as f64 / headers.max(1) as f64;
            scan = !x.from_columns.iter().any(|c| leads(t, c));
            step.why += &format!("; lines of {}, fetched by header", x.to_table);
            step.how = How::LinesOf { link: x.clone() };
        } else if let Some((d, lo, hi)) = &b.date {
            let (from, to) = window;
            let life = (*hi - *lo).num_days().max(1) as f64;
            let part = (to.min(*hi) - from.max(*lo)).num_days().max(1) as f64 / life;
            step.rows = (rows as f64 * part.min(1.0)) as u64;
            step.how = How::Days {
                column: d.clone(),
                from,
                to,
            };
            if leads(t, d) {
                scan = false;
                step.why += &format!("; by its date {d}");
            } else if let Some((k, a, z)) = by_key(&mut l, t, d, window)? {
                scan = false;
                step.why += &format!("; {d} has no index, but {k} grows with it");
                step.how = How::Keys {
                    column: k,
                    from: a,
                    to: z,
                };
            } else {
                step.why += &format!("; by its date {d}, which has no index");
            }
        } else {
            step.why += "; no date to cut it by, so whole";
        }
        let huge = rows > HEAVY_ROWS || t.bytes.unwrap_or(0) > HEAVY_BYTES;
        step.heavy = !local && scan && huge;
        step.seconds = if scan {
            t.bytes.unwrap_or(rows * 200) as f64 / 150e6
        } else {
            0.05
        };
        let per_row = b.seen.per_row * kept as f64 / b.columns.len() as f64;
        if matches!(step.how, How::LinesOf { .. }) {
            later.push((step, kept, each, per_row));
        } else {
            step.bytes = (per_row * step.rows as f64) as u64;
            step.seconds += step.rows as f64 * kept as f64 / speed;
            plan.steps.push(step);
        }
    }
    // lines of lines come after their header, whose number of rows is then known
    while !later.is_empty() {
        let ready = later.iter().position(|(s, ..)| match &s.how {
            How::LinesOf { link } => plan.steps.iter().any(|p| p.table == link.to_table),
            _ => true,
        });
        let (mut step, kept, each, per_row) = later.remove(ready.unwrap_or(0));
        if let How::LinesOf { link } = &step.how {
            let headers = plan
                .steps
                .iter()
                .find(|p| p.table == link.to_table)
                .map_or(0, |p| p.rows);
            step.rows = (each * headers as f64) as u64;
            step.bytes = (per_row * step.rows as f64) as u64;
            step.seconds +=
                step.rows as f64 * kept as f64 / speed + headers as f64 / IN_LIST as f64 * 0.01;
        }
        plan.steps.push(step);
    }
    plan.steps.extend(small);
    fit(&mut plan);
    total(&mut plan);
    Ok(plan)
}

/// The copy, and what is missing from it.
#[derive(Clone, Debug, Default)]
pub struct Copied {
    pub database: Database,
    /// (table, why it is not there or not complete)
    pub left: Vec<(String, String)>,
    pub rows: u64,
    pub bytes: u64,
    pub seconds: f64,
    /// Rows fetched afterwards because a copied row points at them.
    pub fetched_later: u64,
}

/// Keys in one question.
const IN_LIST: usize = 500;
/// Rows in one question, about.
const PORTION: u64 = 100_000;

struct Copier<'a> {
    s: &'a mut dyn Source,
    cat: &'a Catalog,
    plan: &'a Plan,
    tables: HashMap<String, Growing>,
    tell: &'a mut dyn FnMut(&Progress) -> bool,
    started: Instant,
    now: Progress,
    /// Estimated seconds of the steps that are done, and of all.
    behind: f64,
    out: Copied,
}
/// A table that comes in portions; equal texts are kept once.
struct Growing {
    table: Table,
    seen: Vec<HashSet<std::sync::Arc<str>>>,
    bytes: u64,
}
impl Growing {
    fn add(&mut self, t: Table, keep: impl Fn(usize) -> bool) -> u64 {
        let rows: Vec<usize> = (0..t.rows).filter(|r| keep(*r)).collect();
        for ((mine, seen), new) in self
            .table
            .columns
            .iter_mut()
            .zip(&mut self.seen)
            .zip(t.columns)
        {
            mine.cells.reserve(rows.len());
            for r in &rows {
                let v = match &new.cells[*r] {
                    Value::Text(t) => match seen.get(t) {
                        Some(k) => Value::Text(k.clone()),
                        None => {
                            self.bytes += t.len() as u64 + 16;
                            if seen.len() < 200_000 {
                                self.bytes += 24;
                                seen.insert(t.clone());
                            }
                            Value::Text(t.clone())
                        }
                    },
                    v => v.clone(),
                };
                mine.cells.push(v);
            }
            self.bytes += rows.len() as u64 * 24;
        }
        self.table.rows += rows.len();
        rows.len() as u64
    }
}

/// Carry the plan out. A heavy step runs only when its table is in `yes`; else it is left, and said so.
pub fn copy(
    s: &mut dyn Source,
    cat: &Catalog,
    plan: &Plan,
    yes: &[String],
    tell: &mut dyn FnMut(&Progress) -> bool,
) -> Result<Copied> {
    let before = *s.limits();
    let mut c = Copier {
        s,
        cat,
        plan,
        tables: HashMap::new(),
        tell,
        started: Instant::now(),
        now: Progress {
            of: plan.steps.len(),
            ..Progress::default()
        },
        behind: 0.0,
        out: Copied::default(),
    };
    let r = c.all(yes, before);
    let mut out = std::mem::take(&mut c.out);
    let mut tables = std::mem::take(&mut c.tables);
    let seconds = c.started.elapsed().as_secs_f64();
    *s.limits() = before;
    r?;
    // in the order of the catalog
    for t in &cat.tables {
        if let Some(g) = tables.remove(&t.name) {
            out.rows += g.table.rows as u64;
            out.bytes += g.bytes;
            out.database.tables.push(g.table);
        }
    }
    let have: HashSet<&str> = out
        .database
        .tables
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    out.database.declared_links = cat
        .links
        .iter()
        .filter(|x| have.contains(x.from_table.as_str()) && have.contains(x.to_table.as_str()))
        .cloned()
        .collect();
    out.seconds = seconds;
    Ok(out)
}
impl Copier<'_> {
    fn all(&mut self, yes: &[String], before: Limits) -> Result<()> {
        let plan = self.plan;
        let small = |s: &Step| s.how == How::Whole && s.rows <= SMALL_ROWS;
        let line = |s: &Step| matches!(s.how, How::LinesOf { .. });
        let mut lines = Vec::new();
        for step in &plan.steps {
            if step.heavy && !yes.contains(&step.table) {
                let why = format!("reading it means going through all of a big table (about {:.0} s): needs your yes", step.seconds);
                self.out.left.push((step.table.clone(), why));
            } else if line(step) {
                lines.push(step);
            }
        }
        let run = |s: &Step| !line(s) && (!s.heavy || yes.contains(&s.table));
        for step in plan.steps.iter().filter(|s| run(s) && !small(s)) {
            self.pace(step, before);
            self.step(step)?;
            self.finished(step);
        }
        // what copied rows point at, the lines of all headers, and what those point at
        self.up()?;
        let mut done: HashMap<String, HashSet<Vec<String>>> = HashMap::new();
        for step in &lines {
            self.pace(step, before);
            self.lines(step, done.entry(step.table.clone()).or_default())?;
            self.finished(step);
        }
        for _ in 0..2 {
            if self.up()? == 0 {
                break;
            }
            for step in &lines {
                self.lines(step, done.entry(step.table.clone()).or_default())?;
            }
        }
        for step in plan.steps.iter().filter(|s| run(s) && small(s)) {
            self.pace(step, before);
            self.step(step)?;
            self.finished(step);
        }
        self.now.done = plan.steps.len();
        self.say("done")
    }
    fn pace(&mut self, step: &Step, before: Limits) {
        // a heavy step got its yes, so it may also take its time
        let seconds = if step.heavy {
            (step.seconds * 10.0) as u32
        } else {
            0
        };
        *self.s.limits() = Limits {
            rows: usize::MAX >> 1,
            seconds: before.seconds.max(seconds).max(120),
            ..before
        };
    }
    fn finished(&mut self, step: &Step) {
        self.behind += step.seconds;
        self.now.done += 1;
    }
    fn say(&mut self, doing: &str) -> Result<()> {
        self.now.doing = doing.into();
        self.now.bytes = self.tables.values().map(|g| g.bytes).sum();
        self.now.rows = self.tables.values().map(|g| g.table.rows as u64).sum();
        self.now.seconds = self.started.elapsed().as_secs_f64();
        // as fast as so far, compared with what was expected
        let pace = if self.behind > 1.0 {
            self.now.seconds / self.behind
        } else {
            1.0
        };
        self.now.left = Some((self.plan.seconds - self.behind).max(0.0) * pace);
        if (self.tell)(&self.now) {
            Ok(())
        } else {
            Err(Error::Stopped)
        }
    }
    /// One question; its rows go to the table's others. False when the memory is full.
    fn take(
        &mut self,
        step: &Step,
        filter: Filter,
        keep: Option<(&[String], &HashSet<Vec<String>>)>,
    ) -> Result<bool> {
        self.say(&format!("copying {}", step.table))?;
        let used: u64 = self.tables.values().map(|g| g.bytes).sum();
        let room = (self.plan.budget_bytes as u64).saturating_sub(used);
        if room < 1 << 20 {
            self.full(step);
            return Ok(false);
        }
        self.s.limits().bytes = room as usize;
        let info = self
            .cat
            .table(&step.table)
            .ok_or_else(|| Error::Unknown(step.table.clone()))?;
        let columns = info
            .columns
            .iter()
            .map(|c| c.name.clone())
            .filter(|c| !step.left_out.contains(c))
            .collect();
        let r = match self.s.read(&Read {
            table: step.table.clone(),
            columns,
            filter,
            ..Read::default()
        }) {
            Ok(r) => r,
            Err(e @ (Error::Stopped | Error::Login(_) | Error::Open(_))) => return Err(e),
            Err(e) => {
                self.out
                    .left
                    .push((step.table.clone(), format!("not complete: {e}")));
                return Ok(false);
            }
        };
        let g = self
            .tables
            .entry(step.table.clone())
            .or_insert_with(|| Growing {
                seen: vec![HashSet::new(); r.table.columns.len()],
                table: Table {
                    name: r.table.name.clone(),
                    rows: 0,
                    columns: r
                        .table
                        .columns
                        .iter()
                        .map(|c| model::Column {
                            cells: vec![],
                            ..c.clone()
                        })
                        .collect(),
                },
                bytes: 0,
            });
        match keep {
            Some((columns, want)) => {
                let k = tuples(&r.table, columns);
                g.add(r.table, |i| k[i].as_ref().is_some_and(|k| want.contains(k)))
            }
            None => g.add(r.table, |_| true),
        };
        if r.cut.is_some() {
            self.full(step);
        }
        Ok(r.cut.is_none())
    }
    fn full(&mut self, step: &Step) {
        self.out.left.push((
            step.table.clone(),
            "not complete: the memory set aside is full".into(),
        ));
    }
    fn step(&mut self, step: &Step) -> Result<()> {
        let pieces = (step.rows / PORTION + 1).min(200) as i64;
        match &step.how {
            How::Days { column, from, to } => {
                let info = self.cat.table(&step.table).cloned().unwrap_or_default();
                // without an index every portion would read the whole table again
                let pieces = if leads(&info, column) { pieces } else { 1 };
                let span = (*to - *from).num_days() + 1;
                let mut a = *from;
                for i in 1..=pieces {
                    let z = *from + chrono::Duration::days(span * i / pieces - 1);
                    if z < a {
                        continue;
                    }
                    if !self.take(step, days(&info, column, a, z), None)? {
                        break;
                    }
                    a = z + Days::new(1);
                }
            }
            How::Keys { column, from, to } => {
                let mut a = *from;
                for i in 1..=pieces {
                    let z = from + ((to - from) as i128 * i as i128 / pieces as i128) as i64;
                    if z < a {
                        continue;
                    }
                    let f = Filter::Range {
                        column: column.clone(),
                        from: Value::Int(a),
                        to: Value::Int(z),
                    };
                    if !self.take(step, f, None)? {
                        break;
                    }
                    a = z + 1;
                }
            }
            _ => {
                self.take(step, Filter::All, None)?;
            }
        }
        Ok(())
    }
    /// Rows of `step.table` whose `columns` hold one of these keys, given with their values.
    fn fetch(
        &mut self,
        step: &Step,
        columns: &[String],
        want: Vec<(Vec<String>, Vec<Value>)>,
    ) -> Result<()> {
        if want.is_empty() {
            return Ok(());
        }
        let info = self.cat.table(&step.table).cloned().unwrap_or_default();
        let keys: HashSet<Vec<String>> = want.iter().map(|w| w.0.clone()).collect();
        // the part of the key that differs most goes in the list; the others (a year, a company) are few
        let many: Vec<usize> = (0..columns.len())
            .map(|c| want.iter().map(|w| &w.0[c]).collect::<HashSet<_>>().len())
            .collect();
        let main = (0..columns.len()).max_by_key(|c| many[*c]).unwrap_or(0);
        let mut rest = Vec::new();
        for (c, name) in columns.iter().enumerate() {
            if c != main && many[c] <= IN_LIST {
                let values = distinct(want.iter().map(|w| w.1[c].clone()).collect());
                rest.push(Filter::In {
                    column: name.clone(),
                    values,
                });
            }
        }
        let mut list = distinct(want.into_iter().map(|w| w.1[main].clone()).collect());
        let number = |v: &Value| {
            if let Value::Int(i) = v {
                Some(*i)
            } else {
                None
            }
        };
        list.sort_by(|a, b| {
            number(a)
                .cmp(&number(b))
                .then_with(|| spell(a).cmp(&spell(b)))
        });
        let (lo, hi) = (list.first().and_then(number), list.last().and_then(number));
        let dense = lo
            .zip(hi)
            .is_some_and(|(a, z)| list.len() > IN_LIST && (z - a) < 3 * list.len() as i64);
        let indexed = columns.iter().any(|c| leads(&info, c));
        if !indexed
            && self.s.dialect() != Dialect::Sqlite
            && !whole(&info)
            && list.len() > IN_LIST
            && !step.heavy
        {
            let why =
                "some rows that others point at are missing: there is no index to find them by";
            self.out.left.push((step.table.clone(), why.into()));
            return Ok(());
        }
        for part in list.chunks(if dense { 20_000 } else { IN_LIST }) {
            let column = columns[main].clone();
            let mut f = vec![if dense {
                Filter::Range {
                    column,
                    from: part[0].clone(),
                    to: part[part.len() - 1].clone(),
                }
            } else {
                Filter::In {
                    column,
                    values: part.to_vec(),
                }
            }];
            f.extend(rest.iter().cloned());
            if !self.take(step, Filter::And(f), Some((columns, &keys)))? {
                break;
            }
        }
        Ok(())
    }
    /// The lines of all headers copied so far, except those that were fetched before.
    fn lines(&mut self, step: &Step, done: &mut HashSet<Vec<String>>) -> Result<()> {
        let How::LinesOf { link } = &step.how else {
            return Ok(());
        };
        let Some(up) = self.tables.get(&link.to_table) else {
            return Ok(());
        };
        let want = keyed(&up.table, &link.to_columns, |k| done.insert(k.clone()));
        self.fetch(step, &link.from_columns, want)
    }
    /// Rows that copied rows point at and that are outside the window. Returns how many keys were missing.
    fn up(&mut self) -> Result<usize> {
        let plan = self.plan;
        let mut missing = 0;
        for x in &plan.links {
            let cut = |n: &str| {
                plan.steps
                    .iter()
                    .find(|s| s.table == n && s.how != How::Whole)
            };
            // a table copied whole points at all years: only the rows of the window pull others in
            let (Some(step), Some(_)) = (cut(&x.to_table), cut(&x.from_table)) else {
                continue;
            };
            let (Some(a), Some(b)) = (self.tables.get(&x.from_table), self.tables.get(&x.to_table))
            else {
                continue;
            };
            let mut have: HashSet<Vec<String>> = tuples(&b.table, &x.to_columns)
                .into_iter()
                .flatten()
                .collect();
            let had = b.table.rows;
            let want = keyed(&a.table, &x.from_columns, |k| have.insert(k.clone()));
            missing += want.len();
            self.fetch(step, &x.to_columns, want)?;
            let now = self.tables.get(&x.to_table).map_or(0, |t| t.table.rows);
            self.out.fetched_later += (now - had) as u64;
        }
        Ok(missing)
    }
}
/// The keys in a table that `new` lets through, with their values.
fn keyed(
    t: &Table,
    columns: &[String],
    mut new: impl FnMut(&Vec<String>) -> bool,
) -> Vec<(Vec<String>, Vec<Value>)> {
    let at: Vec<usize> = columns
        .iter()
        .filter_map(|c| {
            t.columns
                .iter()
                .position(|x| x.name.eq_ignore_ascii_case(c))
        })
        .collect();
    if at.len() != columns.len() {
        return vec![];
    }
    let mut out = Vec::new();
    for (r, k) in tuples(t, columns).into_iter().enumerate() {
        if let Some(k) = k.filter(|k| new(k)) {
            out.push((
                k,
                at.iter().map(|c| t.columns[*c].cells[r].clone()).collect(),
            ));
        }
    }
    out
}

fn total(p: &mut Plan) {
    p.rows = p.steps.iter().map(|s| s.rows).sum();
    p.bytes = p.steps.iter().map(|s| s.bytes).sum();
    p.seconds = p.steps.iter().map(|s| s.seconds).sum();
}
/// `12,345,678`
pub(crate) fn count(n: u64) -> String {
    let s = n.to_string();
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            o.push(',');
        }
        o.push(c);
    }
    o
}
