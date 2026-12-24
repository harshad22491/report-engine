//! What some rows have in common that the others have not. Rows a SELECT gives and the workbook lacks are
//! forgotten lines when they are few and have nothing in common, and a missing filter when they have.
use crate::mask::Mask;
use crate::values::Values;
use chrono::NaiveDate;
use find::cell::{key, number, show, Key, BLANK};
use model::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Tag {
    Is(Key),
    Empty,
    Filled,
    NotAbove0,
}
/// How likely it is by chance that `hits` of the `n` have it, when `g` of `of` others do, looked for in
/// `tests` ways. None when it is not telling.
fn telling(hits: usize, n: usize, g: usize, of: usize, tests: usize) -> Option<f64> {
    if hits * 10 < n * 9 || g * 10 > of * 3 || of < 10 {
        return None;
    }
    let p = (g as f64 + 1.0) / (of as f64 + 2.0);
    let ways = (0..n - hits).fold(1.0, |w, i| w * (n - i) as f64 / (i + 1) as f64);
    Some(tests as f64 * ways * p.powi(hits as i32)).filter(|x| *x < 0.02)
}
/// Things (lines, documents) that are parted in two, each with its values per column.
type Things<'a> = Vec<(bool, Vec<Vec<&'a Value>>)>;
fn best<'a>(names: &[String], things: &Things<'a>) -> Option<(f64, usize, Tag, &'a Value)> {
    let n = things.iter().filter(|t| t.0).count();
    let of = things.len() - n;
    if n < 2 {
        return None;
    }
    let mut out: Option<(f64, usize, Tag, &'a Value)> = None;
    for c in 0..names.len() {
        let mut all: HashMap<Tag, (usize, usize, &'a Value)> = HashMap::new();
        let mut kinds: HashSet<Key> = HashSet::new();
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
                    kinds.insert(k);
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
            if matches!(t, Tag::Is(_)) && kinds.len() > 60 {
                continue;
            }
            if let Some(p) = telling(hits, n, g, of, names.len() * 3) {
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
fn say(name: &str, t: &Tag, v: &Value, m: &mut Mask) -> String {
    match t {
        Tag::Is(_) => format!("{name} = \"{}\"", m.value(v, false)),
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
    best(&names, &things).is_some()
}

/// The answer of the SELECT, and how to ask the database for more about its rows.
pub struct Rows<'a> {
    pub names: &'a [String],
    pub rows: &'a [Vec<Value>],
    /// Result columns that tell rows apart.
    pub keys: Vec<usize>,
    pub from: NaiveDate,
    pub to: NaiveDate,
}
/// What `extra` have and `good` lack: a result column, or a column of the table the key comes from.
pub fn tie(
    s: &mut dyn source::Source,
    values: Option<&Values>,
    r: &Rows,
    extra: &[usize],
    good: &[usize],
    m: &mut Mask,
) -> Option<String> {
    if extra.len() < 2 {
        return None;
    }
    let step = |v: &[usize], most: usize| -> Vec<usize> {
        let k = v.len().div_ceil(most).max(1);
        v.iter().copied().step_by(k).collect()
    };
    let (extra, good) = (step(extra, 100), step(good, 300));
    let parts: Vec<(bool, usize)> = extra
        .iter()
        .map(|x| (true, *x))
        .chain(good.iter().map(|x| (false, *x)))
        .collect();
    let things: Things = parts
        .iter()
        .map(|(b, x)| (*b, r.rows[*x].iter().map(|v| vec![v]).collect()))
        .collect();
    let mut found = best(r.names, &things).map(|(p, c, t, v)| (p, say(&r.names[c], &t, v, m)));
    let Some(values) = values else {
        return found.map(|f| f.1);
    };
    for k in &r.keys {
        let mut who: HashMap<Key, Option<bool>> = HashMap::new();
        let mut lits: Vec<String> = vec![];
        for (bad, x) in &parts {
            let v = &r.rows[*x][*k];
            if key(v) == BLANK || v.as_date().is_some() {
                continue;
            }
            let new = !who.contains_key(&key(v));
            let e = who.entry(key(v)).or_insert(Some(*bad));
            // the same number on a good row and on an extra one tells nothing
            if *e != Some(*bad) {
                *e = None;
            }
            if new {
                lits.push(match v {
                    Value::Int(i) => i.to_string(),
                    Value::Num(x) => x.to_string(),
                    v => format!("'{}'", show(v).replace('\'', "''")),
                });
            }
        }
        let want: Vec<Key> = who.keys().copied().collect();
        if want.is_empty() {
            continue;
        }
        let mut tables: Vec<(&str, &str)> = vec![];
        for (c, n, _) in values.find(&want) {
            if n * 10 >= want.len() * 9 && !tables.iter().any(|t| t.0 == c.table) {
                tables.push((&c.table, &c.column));
            }
        }
        for (table, column) in tables.into_iter().take(3) {
            let Some((names, rows, at)) = fetch(s, r, table, column, &lits) else {
                continue;
            };
            let mut one: HashMap<Key, Vec<Vec<&Value>>> = HashMap::new();
            for row in &rows {
                let e = one
                    .entry(key(&row[at]))
                    .or_insert_with(|| vec![vec![]; names.len()]);
                row.iter().enumerate().for_each(|(i, v)| e[i].push(v));
            }
            let things: Things = one
                .into_iter()
                .filter_map(|(k, v)| Some(((*who.get(&k)?)?, v)))
                .collect();
            if let Some((p, c, t, v)) = best(&names, &things) {
                if found.as_ref().is_none_or(|f| p < f.0) {
                    found = Some((p, say(&format!("{table}.{}", names[c]), &t, v, m)));
                }
            }
        }
    }
    found.map(|f| f.1)
}
type Fetched = (Vec<String>, Vec<Vec<Value>>, usize);
fn fetch(
    s: &mut dyn source::Source,
    r: &Rows,
    table: &str,
    column: &str,
    lits: &[String],
) -> Option<Fetched> {
    use source::Dialect::*;
    let d = s.dialect();
    let name = |n: &str| match d {
        SqlServer => format!("[{}]", n.replace(']', "]]")),
        MySql => format!("`{}`", n.replace('`', "``")),
        _ => format!("\"{}\"", n.replace('"', "\"\"")),
    };
    let whole = match d {
        Sqlite => name(table),
        _ => table.split('.').map(name).collect::<Vec<_>>().join("."),
    };
    let text = lits.iter().any(|l| l.starts_with('\''));
    let c = match text && d == Sqlite {
        true => format!("TRIM({})", name(column)),
        false => name(column),
    };
    *s.limits() = source::Limits {
        rows: 5000,
        bytes: 32 << 20,
        seconds: 15,
        lock_seconds: 5,
    };
    let q = format!("SELECT * FROM {whole} WHERE {c} IN ({})", lits.join(", "));
    let t = s.select(&q, r.from, r.to).ok()?.table;
    let at = t.columns.iter().position(|x| x.name == column)?;
    let rows = (0..t.rows)
        .map(|i| t.columns.iter().map(|c| c.cells[i].clone()).collect())
        .collect();
    Some((t.columns.iter().map(|c| c.name.clone()).collect(), rows, at))
}
