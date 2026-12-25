//! What some rows have in common that the others have not. Rows a SELECT gives and the workbook lacks are
//! forgotten lines when they are few and have nothing in common, and a missing filter when they have.
use crate::hint;
use crate::mask::Mask;
use crate::values::Values;
use chrono::{Datelike, NaiveDate, Timelike};
use find::cell::{key, number, show, Key, BLANK};
use model::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Tag {
    Is(Key),
    /// One spelling of a word that is written in several ways.
    Spelt(String),
    Empty,
    Filled,
    NotAbove0,
}
/// How likely it is by chance that `hits` of the `n` have it, when `g` of `of` others do, looked for in
/// `tests` ways.
pub fn chance(hits: usize, n: usize, g: usize, of: usize, tests: usize) -> f64 {
    let p = (g as f64 + 1.0) / (of as f64 + 2.0);
    let ways = (0..n - hits).fold(1.0, |w, i| w * (n - i) as f64 / (i + 1) as f64);
    tests as f64 * ways * p.powi(hits as i32)
}
/// The same, or None when it is not telling.
fn telling(hits: usize, n: usize, g: usize, of: usize, tests: usize) -> Option<f64> {
    if hits * 10 < n * 9 || g * 10 > of * 3 || of < 10 {
        return None;
    }
    Some(chance(hits, n, g, of, tests)).filter(|x| *x < 0.02)
}
/// A trait of some of them only: the rest may be lines people forgot. Then hardly any other may have it.
fn partly(hits: usize, n: usize, g: usize, of: usize, tests: usize) -> Option<f64> {
    if hits < 4 || hits * 4 < n || g * 50 > of || of < 100 {
        return None;
    }
    // two in a hundred of the found rows may have it too (a cancelled paper somebody left in), if it is
    // beyond all doubt
    let most = if g * 100 > of { 1e-12 } else { 1e-6 };
    Some(chance(hits, n, g, of, tests)).filter(|x| *x < most)
}
/// Things (lines, documents) that are parted in two, each with its values per column.
type Things<'a> = Vec<(bool, Vec<Vec<&'a Value>>)>;
type Best<'a> = (f64, usize, Tag, &'a Value);
fn best<'a>(names: &[String], things: &Things<'a>, part: bool) -> Option<Best<'a>> {
    let n = things.iter().filter(|t| t.0).count();
    let of = things.len() - n;
    if n < 2 {
        return None;
    }
    let mut out: Option<Best> = None;
    for c in 0..names.len() {
        let mut all: HashMap<Tag, (usize, usize, &'a Value)> = HashMap::new();
        let mut kinds: HashMap<Key, HashSet<&str>> = HashMap::new();
        for (bad, cells) in things {
            let mut tags: HashMap<Tag, &'a Value> = HashMap::new();
            for v in &cells[c] {
                let k = key(v);
                if k == BLANK {
                    tags.insert(Tag::Empty, v);
                    continue;
                }
                tags.insert(Tag::Filled, v);
                if number(v).is_some_and(|x| x <= 0.0) {
                    tags.insert(Tag::NotAbove0, v);
                }
                // a day or a page left out is no filter
                if v.as_date().is_none() {
                    let spelt = kinds.entry(k).or_default();
                    if let Value::Text(t) = v {
                        spelt.insert(t);
                        tags.insert(Tag::Spelt(t.to_string()), v);
                    }
                    tags.insert(Tag::Is(k), v);
                }
            }
            for (t, v) in tags {
                let e = all.entry(t).or_insert((0, 0, v));
                if *bad {
                    e.0 += 1
                } else {
                    e.1 += 1
                }
            }
        }
        for (t, (hits, g, v)) in all {
            if matches!(t, Tag::Spelt(_)) && kinds.get(&key(v)).is_none_or(|s| s.len() < 2) {
                continue;
            }
            // the more values a column has, the easier one of them is found by chance
            let many = match t {
                Tag::Is(_) | Tag::Spelt(_) => kinds.len() / 20,
                _ => 0,
            };
            let tests = names.len() * (3 + many);
            // one value of very many is soon shared by a few; empty or filled is not
            let few = part && (kinds.len() <= 60 || matches!(t, Tag::Empty | Tag::Filled));
            let p = telling(hits, n, g, of, tests);
            if let Some(p) = p.or_else(|| partly(hits, n, g, of, tests).filter(|_| few)) {
                // a value says more than "0 or less" or "filled"
                let p = if matches!(t, Tag::Is(_)) { p * 0.5 } else { p };
                let first = out
                    .as_ref()
                    .is_none_or(|o| p < o.0 || p == o.0 && (c, show(v)) < (o.1, show(o.3)));
                if first {
                    out = Some((p, c, t, v));
                }
            }
        }
    }
    out
}
/// One value of a column with very many: a client, but a page or a parcel just as well.
fn wide(things: &Things, c: usize, t: &Tag) -> bool {
    let all: HashSet<Key> = things
        .iter()
        .flat_map(|t| t.1[c].iter().map(|v| key(v)))
        .collect();
    matches!(t, Tag::Is(_)) && all.len() > 60
}
fn say(name: &str, t: &Tag, v: &Value, m: &mut Mask) -> String {
    match t {
        Tag::Is(_) => format!("{name} = \"{}\"", m.value(v, false)),
        Tag::Spelt(t) => format!(
            "{name} = \"{}\" in this very spelling (the others are written in another way: capitals or spaces)",
            m.value(&Value::text(t), false)
        ),
        Tag::Empty => format!("{name} empty"),
        Tag::Filled => format!("{name} filled"),
        Tag::NotAbove0 => format!("{name} 0 or less"),
    }
}

/// Lines of the workbook: do `bad` share a value of a heading that the rest rarely has?
pub fn lines_tied(reg: &find::reg::Reg, bad: &[usize], all: &[usize], own: usize) -> bool {
    let is: HashSet<usize> = bad.iter().copied().collect();
    let f: Vec<usize> = (0..reg.f.len())
        .filter(|i| *i != own && Some(*i) != reg.day)
        .collect();
    let names: Vec<String> = f.iter().map(|i| reg.f[*i].heading.clone()).collect();
    let things: Things = all
        .iter()
        .map(|l| {
            (
                is.contains(l),
                f.iter().map(|i| vec![&reg.f[*i].y[*l]]).collect(),
            )
        })
        .collect();
    best(&names, &things, false).is_some()
}

/// Things to be told apart, each by the values of its key: rows of the SELECT, lines of the workbook.
pub struct Items<'a> {
    pub bad: Vec<bool>,
    /// What is known of each without asking.
    pub names: Vec<String>,
    pub cells: Vec<Vec<&'a Value>>,
    /// Per key column.
    pub keys: Vec<Vec<&'a Value>>,
    pub day: Vec<Option<NaiveDate>>,
    pub from: NaiveDate,
    pub to: NaiveDate,
}
impl<'a> Items<'a> {
    /// `cells` of the bad ones and of the others, fewer when there are very many.
    pub fn few(bad: &[usize], good: &[usize]) -> Vec<(bool, usize)> {
        let step = |v: &[usize], most: usize| -> Vec<usize> {
            let k = v.len().div_ceil(most).max(1);
            v.iter().copied().step_by(k).collect()
        };
        let b = step(bad, 100).into_iter().map(|x| (true, x));
        b.chain(step(good, 300).into_iter().map(|x| (false, x)))
            .collect()
    }
    /// Only these, here and in the tables beside.
    pub fn keep(&mut self, which: &[bool], sides: &mut [Side]) {
        fn some<T>(v: &mut Vec<T>, which: &[bool]) {
            let mut i = 0;
            v.retain(|_| {
                i += 1;
                which[i - 1]
            });
        }
        some(&mut self.bad, which);
        some(&mut self.cells, which);
        some(&mut self.keys, which);
        some(&mut self.day, which);
        sides.iter_mut().for_each(|s| some(&mut s.rows, which));
    }
}
/// Rows of one table that belong to the items: of the table the key is from, or of one that table points to.
pub struct Side {
    pub name: String,
    /// A list beside the document, many rows for each: its states, its history.
    pub many: bool,
    pub columns: Vec<String>,
    /// Per item.
    pub rows: Vec<Vec<Vec<Value>>>,
}
/// Most tables looked at beyond those the key is from.
const FAR: usize = 8;
/// Most lists beside the documents looked at.
const LISTS: usize = 6;
/// Most rows read from one table.
const ROWS: usize = 20_000;
/// With so many tables and rows something is always shared: a list beside must say it far more clearly.
const CLEAR: f64 = 1e-5;

/// The values as a statement writes them, each once.
fn written<'a>(v: impl Iterator<Item = &'a Value>) -> (Vec<Key>, Vec<String>) {
    let mut had: HashSet<Key> = HashSet::new();
    let (mut keys, mut lits) = (vec![], vec![]);
    for v in v {
        let k = key(v);
        if k == BLANK || v.as_date().is_some() || !had.insert(k) {
            continue;
        }
        keys.push(k);
        lits.push(match v {
            Value::Int(i) => i.to_string(),
            Value::Num(x) => x.to_string(),
            v => format!("'{}'", show(v).replace('\'', "''")),
        });
    }
    (keys, lits)
}
/// The tables the key comes from and the tables those point to.
pub fn sides(s: &mut dyn source::Source, values: Option<&Values>, r: &Items) -> Vec<Side> {
    let mut out: Vec<Side> = vec![];
    let Some(values) = values else { return out };
    // the key, and a number of the document where the key is something else (a date and a customer); it may
    // stand on a part of the lines only
    let id = |v: &Vec<&Value>| {
        let filled = v.iter().filter(|x| !x.is_blank()).count();
        let kinds = written(v.iter().copied()).0.len();
        filled >= 20 && filled * 2 >= v.len() && kinds * 20 >= filled * 19
    };
    let mut by: Vec<(bool, Vec<&Value>)> = (0..r.keys.first().map_or(0, |k| k.len()))
        .map(|k| (true, r.keys.iter().map(|x| x[k]).collect()))
        .collect();
    if !by.iter().any(|b| id(&b.1)) {
        let all = (0..r.names.len()).map(|c| r.cells.iter().map(|x| x[c]).collect());
        by.extend(all.filter(id).take(3).map(|v| (false, v)));
    }
    for (is_key, col) in by {
        let (want, lits) = written(col.iter().copied());
        if want.len() < 2 {
            continue;
        }
        let mut tables: Vec<(&str, &str)> = vec![];
        for (c, n, _) in values.find(&want) {
            // an amount that happens to be there is no number of a document
            let own = is_key || c.keys.len() * 20 >= c.rows as usize * 19;
            if own && n * 10 >= want.len() * 9 && !out.iter().any(|o| o.name == c.table) {
                tables.push((&c.table, &c.column));
            }
        }
        for (table, column) in tables.into_iter().take(4) {
            let of: Vec<Vec<&Value>> = col.iter().map(|v| vec![*v]).collect();
            out.extend(fetch(s, r, table, column, &lits, &of));
        }
    }
    let near = out.len();
    let mut asked = 0;
    for i in 0..near {
        for c in 0..out[i].columns.len() {
            let of: Vec<Vec<&Value>> = out[i]
                .rows
                .iter()
                .map(|v| v.iter().map(|x| &x[c]).collect())
                .collect();
            let (want, lits) = written(of.iter().flatten().copied());
            if want.len() < 2 || asked >= FAR {
                continue;
            }
            // a table where this value stands once, and whose name or column says the same
            let own = crate::bare(&out[i].columns[c]);
            let hit = values.find(&want).into_iter().find(|(u, n, _)| {
                let (t, w) = (crate::bare(&u.table), crate::bare(&u.column));
                n * 10 >= want.len() * 9
                    && u.keys.len() as u64 == u.rows as u64
                    && !out.iter().any(|o| o.name == u.table)
                    && (own == w
                        || w.len() > 2 && own.contains(&w)
                        || own.contains(&t)
                        || t.contains(&own))
            });
            let Some((u, ..)) = hit else { continue };
            asked += 1;
            let new = fetch(s, r, &u.table, &u.column, &lits, &of);
            out.extend(new);
        }
    }
    // lists with many rows for each document, by a column of the same name
    let mut lists: Vec<(usize, usize, usize, &crate::values::Col)> = vec![];
    for i in 0..near {
        for c in 0..out[i].columns.len() {
            let (want, _) = written(out[i].rows.iter().flatten().map(|x| &x[c]));
            if want.len() * 2 < r.bad.len() || want.len() < 10 {
                continue;
            }
            for (u, n, rows) in values.find(&want) {
                let many = rows as usize > n && rows as usize <= n * 60;
                if many
                    && n * 10 >= want.len() * 9
                    && crate::bare(&u.column) == crate::bare(&out[i].columns[c])
                    && !out.iter().any(|o| o.name == u.table)
                    && !lists.iter().any(|l| l.3.table == u.table)
                {
                    lists.push((rows as usize, i, c, u));
                }
            }
        }
    }
    lists.sort_by_key(|l| l.0);
    for (_, i, c, u) in lists.into_iter().take(LISTS) {
        let side = {
            let of: Vec<Vec<&Value>> = (out[i].rows.iter())
                .map(|v| v.iter().map(|x| &x[c]).collect())
                .collect();
            let (_, lits) = written(of.iter().flatten().copied());
            fetch(s, r, &u.table, &u.column, &lits, &of)
        };
        out.extend(side.map(|s| Side { many: true, ..s }));
    }
    out
}
/// What sets them apart, and how many of the bad ones have it.
pub struct Tied {
    /// How likely it is by chance.
    pub p: f64,
    pub text: String,
    pub hits: usize,
    pub of: usize,
    /// Which of the items.
    pub which: Vec<usize>,
}
impl Tied {
    /// "all extra rows", or how many of them.
    pub fn who(&self, what: &str) -> String {
        match self.hits * 10 >= self.of * 9 {
            true => format!("all {what}"),
            false => format!("{} of {} {what}", self.hits, self.of),
        }
    }
}
/// Has the thing with these cells the tag?
fn holds(t: &Tag, cells: &[&Value]) -> bool {
    cells.iter().any(|v| match t {
        Tag::Is(k) => key(v) == *k,
        Tag::Spelt(s) => matches!(v, Value::Text(x) if **x == **s),
        Tag::Empty => key(v) == BLANK,
        Tag::Filled => key(v) != BLANK,
        Tag::NotAbove0 => number(v).is_some_and(|x| x <= 0.0),
    })
}
/// What the bad ones have and the others lack: a value of a result column, or of a table their key leads to.
/// `part`: of a good part of the bad ones is enough when none of the others has it.
pub fn tie(r: &Items, sides: &[Side], part: bool, m: &mut Mask) -> Option<Tied> {
    let n = r.bad.iter().filter(|b| **b).count();
    if n < 2 {
        return None;
    }
    let days: HashSet<NaiveDate> = (0..r.bad.len())
        .filter(|i| r.bad[*i])
        .filter_map(|i| r.day[i])
        .collect();
    let mut found: Option<(f64, Tied)> = None;
    let mut look = |table: &str, names: &[String], things: &Things, item: &[usize], most: f64| {
        if let Some((p, c, t, v)) = best(names, things, part).filter(|b| b.0 < most) {
            let of = things.iter().filter(|x| x.0).count();
            let on = (0..things.len()).filter(|i| things[*i].0 && holds(&t, &things[*i].1[c]));
            let which: Vec<usize> = on.map(|i| item[i]).collect();
            let hits = which.len();
            let on: HashSet<_> = which.iter().map(|i| r.day[*i]).collect();
            if hits * 10 < of * 9 && on.len() < 3 {
                return;
            }
            // forgotten lines of one or two days share many a number
            if wide(things, c, &t) && days.len() < 3 {
                return;
            }
            if found.as_ref().is_none_or(|f| p < f.0) {
                let text = say(&format!("{table}{}", names[c]), &t, v, m);
                found = Some((
                    p,
                    Tied {
                        p,
                        text,
                        hits,
                        of,
                        which,
                    },
                ));
            }
        }
    };
    let own: Things = (r.bad.iter().zip(&r.cells))
        .map(|(b, c)| (*b, c.iter().map(|v| vec![*v]).collect()))
        .collect();
    look(
        "",
        &r.names,
        &own,
        &(0..r.bad.len()).collect::<Vec<_>>(),
        1.0,
    );
    // the same key among both tells nothing
    let mut who: HashMap<Vec<Key>, Option<bool>> = HashMap::new();
    let k = |i: usize| r.keys[i].iter().map(|v| key(v)).collect::<Vec<_>>();
    for (i, b) in r.bad.iter().enumerate() {
        let e = who.entry(k(i)).or_insert(Some(*b));
        if *e != Some(*b) {
            *e = None;
        }
    }
    for side in sides {
        let mut had = HashSet::new();
        let mut item = vec![];
        let things: Things = (0..r.bad.len())
            .filter(|i| !side.rows[*i].is_empty() && had.insert(k(*i)))
            .filter_map(|i| {
                let cells = (0..side.columns.len())
                    .map(|c| side.rows[i].iter().map(|x| &x[c]).collect())
                    .collect();
                let bad = (*who.get(&k(i))?)?;
                item.push(i);
                Some((bad, cells))
            })
            .collect();
        look(
            &format!("{}.", side.name),
            &side.columns,
            &things,
            &item,
            if side.many { CLEAR } else { 1.0 },
        );
    }
    // a day of the week: over days, not over lines, for a day may have been forgotten whole
    if found.is_none() {
        let share = |w: chrono::Weekday, bad: bool| {
            let d: HashSet<NaiveDate> = (0..r.bad.len())
                .filter(|i| r.bad[*i] == bad)
                .filter_map(|i| r.day[i])
                .collect();
            let n = d.iter().filter(|d| d.weekday() == w).count();
            n as f64 / d.len().max(1) as f64
        };
        let w = days.iter().next().map(|d| d.weekday());
        if let Some(w) = w.filter(|w| days.len() >= 4 && share(*w, true) == 1.0) {
            if share(w, false) <= 0.3 {
                let text = format!("a report date that is a {}", hint::weekday(w));
                found = Some((
                    0.0,
                    Tied {
                        p: chance(
                            days.len(),
                            days.len(),
                            (share(w, false) * 1000.0) as usize,
                            1000,
                            7,
                        ),
                        text,
                        hits: n,
                        of: n,
                        which: vec![],
                    },
                ));
            }
        }
    }
    found.map(|f| f.1)
}
/// Nearly all of the bad ones are the second line, or a later one, of the same X: the name of X.
/// `groups`: per column, the value of each thing in its order.
pub fn seconds(names: &[String], groups: &[Vec<Key>], bad: &[bool]) -> Option<usize> {
    let n = bad.iter().filter(|b| **b).count();
    if n < 3 {
        return None;
    }
    let mut out: Option<(f64, usize)> = None;
    for (c, g) in groups.iter().enumerate() {
        let mut had: HashSet<Key> = HashSet::new();
        let (mut hits, mut others) = (0, 0);
        for (k, b) in g.iter().zip(bad) {
            if *k != BLANK && !had.insert(*k) {
                if *b {
                    hits += 1
                } else {
                    others += 1
                }
            }
        }
        if let Some(p) = telling(hits, n, others, bad.len() - n, names.len()) {
            if out.is_none_or(|o| p < o.0) {
                out = Some((p, c));
            }
        }
    }
    out.map(|o| o.1)
}
/// Most of the bad ones are the last line of the same X, where X has several: X, how many, and how likely that
/// is by chance. The others may be slips.
/// `bad`: None for a line that is not to be told about but has its place in the order.
pub fn lasts(groups: &[Vec<Key>], bad: &[Option<bool>]) -> Option<(f64, usize, usize)> {
    let n = bad.iter().filter(|b| **b == Some(true)).count();
    let of = bad.iter().filter(|b| **b == Some(false)).count();
    let mut out: Option<(f64, usize, usize)> = None;
    for (c, g) in groups.iter().enumerate() {
        let mut had: HashMap<Key, (usize, usize)> = HashMap::new();
        for (i, k) in g.iter().enumerate().filter(|x| *x.1 != BLANK) {
            let e = had.entry(*k).or_insert((0, i));
            *e = (e.0 + 1, i);
        }
        let last = |b: bool| {
            let v = had.values().filter(|e| e.0 > 1 && bad[e.1] == Some(b));
            v.count()
        };
        let (hits, others) = (last(true), last(false));
        if hits < 4 || hits * 10 < n * 7 || others * 10 > of * 3 || of < 10 {
            continue;
        }
        let p = chance(hits, n, others, of, groups.len());
        if p < 0.02 && out.is_none_or(|o| p < o.0) {
            out = Some((p, c, hits));
        }
    }
    out
}
/// The hour of a time of day or of a date with one: minutes since midnight.
fn minutes(v: &Value) -> Option<i64> {
    let of = |t: chrono::NaiveTime| (t.num_seconds_from_midnight() / 60) as i64;
    match v {
        Value::DateTime(t) => Some(of(t.time())),
        Value::Text(t) => {
            let t = t.trim();
            let t = t.rsplit_once([' ', 'T']).map_or(t, |x| x.1);
            ["%H:%M", "%H:%M:%S", "%H:%M:%S%.f"]
                .iter()
                .find_map(|f| chrono::NaiveTime::parse_from_str(t, f).ok())
                .map(of)
        }
        _ => None,
    }
}
/// The bad ones are those from some hour on (`true`), or those before it: column, that, the hour.
pub fn cut_off(r: &Items, sides: &[Side]) -> Option<(String, bool, String)> {
    let mut out: Option<(usize, String, bool, i64)> = None;
    let mut look = |name: String, t: Vec<(bool, i64)>| {
        let n = t.iter().filter(|x| x.0).count();
        let of = t.len() - n;
        if n < 3 || of < 10 {
            return;
        }
        let mut hours: Vec<i64> = t.iter().map(|x| x.1).collect();
        hours.sort_unstable();
        hours.dedup();
        for h in &hours[1..] {
            for on in [true, false] {
                let hits = t.iter().filter(|x| x.0 && (x.1 >= *h) == on).count();
                let wrong = t.iter().filter(|x| !x.0 && (x.1 >= *h) == on).count();
                if hits * 10 >= n * 9
                    && wrong * 20 <= of
                    && wrong * 5 <= n
                    && out.as_ref().is_none_or(|o| n - hits + wrong < o.0)
                {
                    // the round hour between the two sides
                    let below = hours.iter().rev().find(|x| *x < h).copied().unwrap_or(0);
                    let round = [60, 30, 15, 5].iter().find_map(|k| {
                        let x = h - h % k;
                        (x > below).then_some(x)
                    });
                    out = Some((n - hits + wrong, name.clone(), on, round.unwrap_or(*h)));
                }
            }
        }
    };
    for (c, name) in r.names.iter().enumerate() {
        let t = (r.bad.iter().zip(&r.cells)).filter_map(|(b, v)| Some((*b, minutes(v[c])?)));
        look(name.clone(), t.collect());
    }
    for s in sides.iter().filter(|s| !s.many) {
        for (c, name) in s.columns.iter().enumerate() {
            let t = r.bad.iter().zip(&s.rows);
            let t = t.filter_map(|(b, v)| Some((*b, minutes(&v.first()?[c])?)));
            look(format!("{}.{name}", s.name), t.collect());
        }
    }
    out.map(|(_, name, on, h)| (name, on, format!("{:02}:{:02}", h / 60, h % 60)))
}
/// The rows of a table whose `column` holds a value of each item.
fn fetch(
    s: &mut dyn source::Source,
    r: &Items,
    table: &str,
    column: &str,
    lits: &[String],
    of: &[Vec<&Value>],
) -> Option<Side> {
    let d = s.dialect();
    let whole = hint::table(d, table);
    let text = lits.iter().any(|l| l.starts_with('\''));
    let c = match text && d == source::Dialect::Sqlite {
        true => format!("TRIM({})", hint::name(d, column)),
        false => hint::name(d, column),
    };
    *s.limits() = source::Limits {
        rows: ROWS,
        bytes: 32 << 20,
        seconds: 15,
        lock_seconds: 5,
    };
    let mut ask = |c: &str| {
        let q = format!("SELECT * FROM {whole} WHERE {c} IN ({})", lits.join(", "));
        // cut short, what is missing would look like a trait
        let a = s.select(&q, r.from, r.to).ok();
        a.filter(|a| a.cut.is_none()).map(|a| a.table)
    };
    let mut t = ask(&c)?;
    // 4711 in the workbook, 0004711 in the database
    let digits = |l: &String| l.trim_matches('\'').bytes().all(|b| b.is_ascii_digit());
    if t.rows == 0 && lits.iter().all(digits) {
        t = ask(&match d {
            source::Dialect::SqlServer => format!("TRY_CAST({c} AS DECIMAL(38, 0))"),
            source::Dialect::MySql => format!("TRIM(LEADING '0' FROM {c})"),
            _ => format!("LTRIM({c}, '0')"),
        })?;
    }
    let at = t.columns.iter().position(|x| x.name == column)?;
    let mut by: HashMap<Key, Vec<usize>> = HashMap::new();
    for i in 0..t.rows {
        by.entry(key(&t.columns[at].cells[i])).or_default().push(i);
    }
    let rows = of
        .iter()
        .map(|v| {
            let mut had = HashSet::new();
            v.iter()
                .map(|v| key(v))
                .filter(|k| had.insert(*k))
                .flat_map(|k| by.get(&k).into_iter().flatten())
                .map(|i| t.columns.iter().map(|c| c.cells[*i].clone()).collect())
                .collect()
        })
        .collect();
    Some(Side {
        name: table.to_string(),
        many: false,
        columns: t.columns.iter().map(|c| c.name.clone()).collect(),
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_trait_of_a_part() {
        assert!(partly(22, 33, 3, 261, 100).is_some());
        // too many of the found rows have it, or too few of the others
        assert!(partly(22, 33, 6, 261, 100).is_none());
        assert!(partly(5, 20, 5, 261, 100).is_none());
        assert!(partly(3, 5, 0, 261, 100).is_none());
    }
}
