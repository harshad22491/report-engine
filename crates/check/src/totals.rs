//! Totals and counts cover the lines of their own block and period: neither fewer nor more.
use crate::align::skeleton;
use crate::read::{Grid, V};
use crate::refs::{self, letters, Piece};
use crate::same::{close, month_word, plain, words};
use crate::{Both, Faults, Kind, Who};
use chrono::{Datelike, NaiveDate};
use model::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// What the lines under one total have in common.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    Sheet,
    Date(usize, Span),
    Field(usize),
    /// Lines that stand together with nothing between them.
    Run,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Span {
    Year,
    Month,
    Half,
    Ten,
    Day,
}
fn span(d: NaiveDate, s: Span) -> String {
    let part = |n: u32| d.day().saturating_sub(1) / n;
    match s {
        Span::Year => d.format("%Y").to_string(),
        Span::Month => d.format("%B %Y").to_string(),
        Span::Half => format!(
            "{} half of {}",
            ["first", "second"][part(15).min(1) as usize],
            d.format("%B %Y")
        ),
        Span::Ten => {
            let p = part(10).min(2);
            let end = ["10", "20", "end"][p as usize];
            format!("{} to {end} {}", p * 10 + 1, d.format("%B %Y"))
        }
        Span::Day => d.format("%-d %b %Y").to_string(),
    }
}
/// One sheet as rows of lines, old file or new.
struct Page<'a> {
    g: &'a Grid,
    lines: BTreeMap<u32, Who>,
    /// How many breaks stand above a line.
    run: HashMap<u32, usize>,
}
impl<'a> Page<'a> {
    fn new(g: &'a Grid, lines: BTreeMap<u32, Who>) -> Self {
        let mut run = HashMap::new();
        let (mut n, mut last) = (0, None);
        for r in lines.keys() {
            if last.is_some_and(|l| l + 1 != *r) {
                n += 1;
            }
            last = Some(*r);
            run.insert(*r, n);
        }
        Page { g, lines, run }
    }
    fn key(&self, b: &Both, row: u32, k: Key) -> Option<String> {
        let v = |f: usize| &b.record(self.lines[&row]).cells[f].value;
        match k {
            Key::Sheet => Some(String::new()),
            Key::Run => Some(self.run[&row].to_string()),
            Key::Date(f, s) => v(f).as_date().map(|d| span(d, s)),
            Key::Field(f) => Some(v(f)).filter(|v| !v.is_blank()).map(crate::same::show),
        }
    }
    /// Formulas outside the lines that take in rows of lines: row, column, first and last row they cover.
    fn totals(&self) -> Vec<(u32, u32, u32, u32)> {
        let mut out = vec![];
        let (Some(first), Some(last)) = (self.lines.keys().next(), self.lines.keys().next_back())
        else {
            return out;
        };
        for (r, cells) in self.g.rows.iter().filter(|x| !self.lines.contains_key(x.0)) {
            for (c, x) in cells {
                let Some(f) = &x.f else { continue };
                let sum = f.to_uppercase();
                for p in refs::pieces(f) {
                    let Piece::Area(a) = p else { continue };
                    let own = a.sheet.as_ref().is_none_or(|s| *s == self.g.name);
                    let (from, to) = (a.from.row.min(a.last().row), a.from.row.max(a.last().row));
                    let area = a.to.is_some() || sum.starts_with("SUM(");
                    if own
                        && area
                        && !(from..=to).contains(r)
                        && from > 0
                        && a.from.col > 0
                        && from <= *last
                        && to >= *first
                    {
                        out.push((*r, *c, from, to));
                    }
                }
            }
        }
        out
    }
    fn label(&self, row: u32) -> String {
        let t = |c: &crate::read::Cell| match &c.v {
            V::Text(t) if c.f.is_none() => Some(t.trim().to_string()),
            _ => None,
        };
        let v: Vec<String> = self
            .g
            .rows
            .get(&row)
            .into_iter()
            .flat_map(|r| r.values().filter_map(t))
            .collect();
        v.join(" ").trim().to_string()
    }
}
fn majority(x: impl Iterator<Item = String>) -> Option<(String, f64)> {
    let mut n: BTreeMap<String, usize> = BTreeMap::new();
    let mut all = 0usize;
    for v in x {
        *n.entry(v).or_default() += 1;
        all += 1;
    }
    n.into_iter()
        .max_by_key(|x| x.1)
        .map(|(v, k)| (v, k as f64 / all as f64))
}
/// Do the lines from..=to share this key, and does nothing outside them have it? A few wrong dates are forgiven.
fn whole(b: &Both, p: &Page, k: Key, from: u32, to: u32) -> bool {
    let inside = p
        .lines
        .range(from..=to)
        .filter_map(|(r, _)| p.key(b, *r, k));
    let Some((own, share)) = majority(inside) else {
        return false;
    };
    let all: Vec<u32> = p
        .lines
        .keys()
        .copied()
        .filter(|r| p.key(b, *r, k).as_ref() == Some(&own))
        .collect();
    let hit = all.iter().filter(|r| (from..=to).contains(r)).count();
    share >= 0.95 && hit as f64 >= 0.95 * all.len() as f64
}
fn month_in(label: &str) -> Option<u32> {
    words(label).iter().find_map(|w| month_word(w))
}

pub fn check(b: &Both, out: &mut Faults) {
    let mut old: BTreeMap<&str, Page> = BTreeMap::new();
    for (s, side) in &b.plan.sheets {
        if let Some(g) = b.before.sheet(s) {
            old.insert(
                s,
                Page::new(
                    g,
                    side.lines.iter().map(|(r, n)| (*r, Who::Old(*n))).collect(),
                ),
            );
        }
    }
    let now: BTreeMap<&str, Page> = b
        .faces
        .iter()
        .map(|(s, f)| (s.as_str(), Page::new(b.grid(s), f.lines.clone())))
        .collect();
    let keys = keys(b);
    formulas(b, &old, &now, &keys, out);
    running(b, &old, &now, &keys, out);
    typed(b, &old, &now, &keys, out);
}
/// From the widest to the narrowest: of two that explain the old totals equally well the first is taken.
fn keys(b: &Both) -> Vec<Key> {
    let mut out = vec![Key::Sheet];
    let own = |f: &usize| Some(*f) != b.plan.across && !b.plan.measures.contains(f);
    let fields: Vec<usize> = (0..b.region.fields.len()).filter(own).collect();
    let share = |f: usize, is: fn(&Value) -> bool| {
        let n = b
            .region
            .rows
            .iter()
            .filter(|r| is(&r.cells[f].value))
            .count();
        n as f64 / b.region.rows.len().max(1) as f64
    };
    let dates: Vec<usize> = fields
        .iter()
        .copied()
        .filter(|f| share(*f, |v| v.as_date().is_some()) > 0.9)
        .collect();
    for s in [Span::Year, Span::Month, Span::Half, Span::Ten, Span::Day] {
        out.extend(dates.iter().map(|f| Key::Date(*f, s)));
    }
    let texts = fields
        .iter()
        .copied()
        .filter(|f| share(*f, |v| matches!(v, Value::Text(_))) > 0.9);
    out.extend(texts.map(Key::Field));
    out.push(Key::Run);
    out
}
fn formulas(
    b: &Both,
    old: &BTreeMap<&str, Page>,
    now: &BTreeMap<&str, Page>,
    keys: &[Key],
    out: &mut Faults,
) {
    let mut spans: HashMap<&str, BTreeSet<(u32, u32, u32)>> = HashMap::new();
    for (s, p) in old {
        for (r, _, a, z) in p.totals() {
            if p.lines.range(a..=z).next().is_some() {
                spans.entry(s).or_default().insert((r, a, z));
            }
        }
    }
    let all: usize = spans.values().map(BTreeSet::len).sum();
    if all == 0 {
        return;
    }
    let mut fits: HashMap<(&str, u32, u32, u32), Vec<Key>> = HashMap::new();
    let mut votes: HashMap<Key, usize> = HashMap::new();
    for (s, v) in &spans {
        for (r, a, z) in v {
            let good: Vec<Key> = keys
                .iter()
                .copied()
                .filter(|k| whole(b, &old[s], *k, *a, *z))
                .collect();
            for k in &good {
                *votes.entry(*k).or_default() += 1;
            }
            fits.insert((s, *r, *a, *z), good);
        }
    }
    // Words such as “June total” tell a month even while there is only one of them.
    let named = keys.iter().copied().find(|k| {
        let Key::Date(f, Span::Month) = k else {
            return false;
        };
        spans.iter().all(|(s, v)| {
            v.iter().all(|(r, a, z)| {
                let p = &old[s];
                let days = p
                    .lines
                    .range(a..=z)
                    .filter_map(|(_, w)| b.record(*w).cells[*f].value.as_date());
                let own = majority(days.map(|d| d.month().to_string())).map(|x| x.0);
                month_in(&p.label(*r)).is_some_and(|m| Some(m.to_string()) == own)
            })
        })
    });
    let best = named.or_else(|| {
        let top = keys
            .iter()
            .map(|k| votes.get(k).copied().unwrap_or(0))
            .max()?;
        let k = keys.iter().copied().find(|k| votes.get(k) == Some(&top))?;
        (top * 10 >= all * 6).then_some(k)
    });
    if best.is_none() {
        out.unsure
            .push("which lines a new total should add: the old totals follow no one rule".into());
    }
    // Totals that take in other totals of the same column are only right where people did so.
    let nested = |p: &Page, r: u32, c: u32, a: u32, z: u32, totals: &HashSet<(u32, u32)>| {
        (a..=z).any(|x| x != r && !p.lines.contains_key(&x) && totals.contains(&(x, c)))
    };
    let sums =
        |p: &Page| -> HashSet<(u32, u32)> { p.totals().into_iter().map(|t| (t.0, t.1)).collect() };
    let people_nest = old.values().any(|p| {
        let t = sums(p);
        p.totals()
            .iter()
            .any(|(r, c, a, z)| nested(p, *r, *c, *a, *z, &t))
    });
    for (s, p) in now {
        let face = &b.faces[*s];
        let shift = b.shifts.get(*s);
        let mine = p.totals();
        let columns = sums(p);
        if face.fresh {
            for (f, c) in &face.cols {
                let everywhere = old.iter().all(|(s, p)| {
                    let own = b.plan.sheets[*s].cols.get(f);
                    own.is_some_and(|own| p.totals().iter().any(|t| t.1 == *own))
                });
                if everywhere && !mine.iter().any(|t| t.1 == *c) {
                    let head = &b.region.fields[*f].heading;
                    out.add(
                        Kind::Total,
                        s,
                        None,
                        format!(
                            "the total of “{head}” that every other sheet has is missing here."
                        ),
                    );
                }
            }
        }
        for (r, c, a, z) in mine {
            // the total as it was, if it was there
            let before = shift.and_then(|x| {
                let o = *x.rows.iter().find(|(_, n)| **n == r)?.0;
                let oc = *x.cols.iter().find(|(_, n)| **n == c)?.0;
                old[s].totals().into_iter().find(|t| t.0 == o && t.1 == oc)
            });
            let key = match before {
                Some((o, _, a, z)) => match fits.get(&(*s, o, a, z)) {
                    Some(v) => named
                        .or(best)
                        .filter(|k| v.contains(k) || named.is_some())
                        .or(v.first().copied()),
                    None => None,
                },
                None => best,
            };
            let Some(key) = key else { continue };
            let label = p.label(r);
            let title = if label.is_empty() {
                "this total".to_string()
            } else {
                format!("the total “{label}”")
            };
            // on a new sheet every line is new, also a name that only went on to it
            let there = |w: &Who| !face.fresh && matches!(w, Who::Old(_));
            let inside: Vec<(u32, Who)> = p.lines.range(a..=z).map(|(r, w)| (*r, *w)).collect();
            if inside.is_empty() {
                out.add(
                    Kind::Total,
                    s,
                    Some((r, c)),
                    format!("{title} covers rows {a} to {z}, and none of the lines stands there."),
                );
                continue;
            }
            // the old lines under it say what it is for
            let sayers: Vec<u32> = match inside.iter().any(|x| there(&x.1)) {
                true => inside.iter().filter(|x| there(&x.1)).map(|x| x.0).collect(),
                false => inside.iter().map(|x| x.0).collect(),
            };
            let Some((own, _)) = majority(sayers.iter().filter_map(|r| p.key(b, *r, key))) else {
                continue;
            };
            let of = if own.is_empty() || key == Key::Run {
                "its block".to_string()
            } else {
                own.clone()
            };
            let fresh = |r: &u32| !there(&p.lines[r]);
            let more: Vec<u32> = inside
                .iter()
                .map(|x| x.0)
                .filter(fresh)
                .filter(|r| p.key(b, *r, key).is_some_and(|k| k != own))
                .collect();
            let fewer: Vec<u32> = p
                .lines
                .keys()
                .copied()
                .filter(fresh)
                .filter(|r| !(a..=z).contains(r) && p.key(b, *r, key).as_ref() == Some(&own))
                .collect();
            let range = format!("{0}{a}:{0}{z}", letters(c));
            if let Some(x) = more.first() {
                let other = p.key(b, *x, key).unwrap_or_default();
                let other = if key == Key::Run {
                    "of another block".into()
                } else {
                    format!("of {other}")
                };
                out.add(Kind::Total, s, Some((r, c)), format!("{title} should add only the lines of {of}, but {range} also takes in {} line(s) {other}, from row {x} on.", more.len()));
            } else if let Some(x) = fewer.first() {
                out.add(Kind::Total, s, Some((r, c)), format!("{title} should add every line of {of}, but {range} leaves out {} of them, such as row {x}.", fewer.len()));
            } else if !people_nest && nested(p, r, c, a, z, &columns) {
                out.add(
                    Kind::Total,
                    s,
                    Some((r, c)),
                    format!("{title} counts another total as well: {range}."),
                );
            } else if let (Some(_), Some(m), Key::Date(f, Span::Month)) =
                (named, month_in(&label), key)
            {
                let day = b.record(p.lines[&sayers[0]]).cells[f].value.as_date();
                if day.is_some_and(|d| d.month() != m) {
                    out.add(
                        Kind::Total,
                        s,
                        Some((r, c)),
                        format!("{title} stands under the lines of {of}."),
                    );
                }
            }
        }
    }
}
/// Sums inside the lines that run from the first line of a period to their own.
fn running(
    b: &Both,
    old: &BTreeMap<&str, Page>,
    now: &BTreeMap<&str, Page>,
    keys: &[Key],
    out: &mut Faults,
) {
    type Sum = (u32, u32, u32);
    let sums = |p: &Page, only_new: bool| -> Vec<Sum> {
        let mut out = vec![];
        for (r, w) in &p.lines {
            if only_new && matches!(w, Who::Old(_)) {
                continue;
            }
            for (c, x) in p.g.rows.get(r).into_iter().flatten() {
                for q in x.f.iter().flat_map(|f| refs::pieces(f)) {
                    let Piece::Area(a) = q else { continue };
                    let last = a.last();
                    if a.sheet.is_none()
                        && a.to.is_some()
                        && a.from.fixed_row
                        && !last.fixed_row
                        && last.row == *r
                    {
                        out.push((*r, *c, a.from.row));
                    }
                }
            }
        }
        out
    };
    // the first line of the period of every line
    let starts = |p: &Page, k: Key| -> HashMap<u32, u32> {
        let mut first: HashMap<String, u32> = HashMap::new();
        let mut out = HashMap::new();
        for r in p.lines.keys() {
            if let Some(v) = p.key(b, *r, k) {
                out.insert(*r, *first.entry(v).or_insert(*r));
            }
        }
        out
    };
    let known: Vec<(&&str, Vec<Sum>)> = old.iter().map(|(s, p)| (s, sums(p, false))).collect();
    let all: usize = known.iter().map(|x| x.1.len()).sum();
    if all < 3 {
        return;
    }
    let score = |k: &Key| -> usize {
        known
            .iter()
            .map(|(s, v)| {
                let first = starts(&old[**s], *k);
                v.iter().filter(|(r, _, a)| first.get(r) == Some(a)).count()
            })
            .sum()
    };
    let Some(key) = keys.iter().copied().find(|k| score(k) * 10 >= all * 9) else {
        return;
    };
    for (s, p) in now {
        let first = starts(p, key);
        for (r, c, a) in sums(p, true) {
            if let Some(want) = first.get(&r).filter(|w| **w != a) {
                out.add(
                    Kind::Formula,
                    s,
                    Some((r, c)),
                    format!("this running sum should begin at row {want}, it begins at row {a}."),
                );
            }
        }
    }
}
/// Totals and counts that are typed: they equal the sum or the number of the lines now.
fn typed(
    b: &Both,
    old: &BTreeMap<&str, Page>,
    now: &BTreeMap<&str, Page>,
    keys: &[Key],
    out: &mut Faults,
) {
    // what stands at a cell outside the lines should say, if it belongs to the lines right above it
    let above = |p: &Page, r: u32, k: Key| -> Option<Vec<u32>> {
        let near = *p.lines.range(..r).next_back()?.0;
        let own = p.key(b, near, k)?;
        Some(
            p.lines
                .keys()
                .copied()
                .filter(|x| p.key(b, *x, k).as_ref() == Some(&own))
                .collect(),
        )
    };
    let sum = |p: &Page, rows: &[u32], c: u32| {
        rows.iter()
            .filter_map(|r| p.g.at(*r, c).v.num())
            .sum::<f64>()
    };
    let one_number = |t: &str| {
        let n: Vec<u32> = words(t).iter().filter_map(|w| w.parse().ok()).collect();
        (n.len() == 1).then(|| n[0])
    };
    let mut cells: Vec<(&str, u32, u32, f64)> = vec![];
    let mut counts: HashMap<String, Vec<(&str, u32, u32)>> = HashMap::new();
    for (s, p) in old {
        let side = &b.plan.sheets[*s];
        for (r, row) in
            p.g.rows
                .range(side.first..)
                .filter(|x| !p.lines.contains_key(x.0))
        {
            for (c, x) in row.iter().filter(|x| x.1.typed()) {
                match &x.v {
                    V::Num(n) if *n != 0.0 => cells.push((s, *r, *c, *n)),
                    V::Text(t) => {
                        if let Some(n) = one_number(t) {
                            counts.entry(skeleton(t)).or_default().push((s, *r, n));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let near = |a: f64, b: f64| close(a, b) || (a - b).abs() < 0.006;
    let sum_key = keys.iter().copied().find(|k| {
        let hit = cells.iter().filter(|(s, r, c, n)| {
            above(&old[s], *r, *k).is_some_and(|v| v.len() > 1 && near(sum(&old[s], &v, *c), *n))
        });
        let hit = hit.count();
        hit > 0 && hit * 10 >= cells.len() * 6
    });
    let count_key: HashMap<&String, Key> = counts
        .iter()
        .filter_map(|(t, v)| {
            let k = keys.iter().copied().find(|k| {
                let hit = v.iter().filter(|(s, r, n)| {
                    above(&old[s], *r, *k).is_some_and(|x| x.len() as u32 == *n)
                });
                v.len() > 1 && hit.count() * 10 >= v.len() * 8
            })?;
            Some((t, k))
        })
        .collect();
    for (s, p) in now {
        let shift = b.shifts.get(*s);
        // cells of the old file that say something else now, and those that say the same
        let was = |r: u32, c: u32| {
            let x = shift?;
            let o = *x.rows.iter().find(|(_, n)| **n == r)?.0;
            let oc = *x.cols.iter().find(|(_, n)| **n == c)?.0;
            Some((o, oc, old[s].g.at(o, oc).clone()))
        };
        let mut proved: HashSet<(u32, u32)> = HashSet::new();
        for (r, row) in p.g.rows.iter().filter(|x| !p.lines.contains_key(x.0)) {
            for (c, x) in row.iter().filter(|x| x.1.typed()) {
                let before = was(*r, *c).filter(|x| !x.2.empty());
                match &x.v {
                    V::Num(n) => {
                        let Some(k) = sum_key else { continue };
                        let Some(rows) = above(p, *r, k) else {
                            continue;
                        };
                        // an old number that never was a sum is not one now
                        let fit = before.as_ref().is_none_or(|(o, oc, v)| {
                            let v = v.v.num().unwrap_or(f64::NAN);
                            above(&old[s], *o, k).is_some_and(|w| near(sum(&old[s], &w, *oc), v))
                        });
                        let want = sum(p, &rows, *c);
                        let new = rows.iter().any(|r| matches!(p.lines[r], Who::New(_)));
                        if fit && new && !near(want, *n) {
                            out.add(
                                Kind::Total,
                                s,
                                Some((*r, *c)),
                                format!(
                                    "this typed total should be {}, found {}.",
                                    plain(want),
                                    plain(*n)
                                ),
                            );
                        }
                        if fit {
                            proved.insert((*r, *c));
                        }
                    }
                    V::Text(t) => {
                        let (Some(k), Some(n)) = (count_key.get(&skeleton(t)), one_number(t))
                        else {
                            continue;
                        };
                        let Some(rows) = above(p, *r, *k) else {
                            continue;
                        };
                        let new = rows.iter().any(|r| matches!(p.lines[r], Who::New(_)));
                        if new && rows.len() as u32 != n {
                            out.add(
                                Kind::Total,
                                s,
                                Some((*r, *c)),
                                format!("“{}” should count {} lines.", t.trim(), rows.len()),
                            );
                        }
                        proved.insert((*r, *c));
                    }
                    _ => {}
                }
            }
        }
        let Some(x) = shift else { continue };
        for (o, oc) in &x.soft {
            let at = (x.row(*o), x.col(*oc));
            if !proved.contains(&at) {
                let was = crate::same::show_cell(old[s].g.at(*o, *oc));
                let is = crate::same::show_cell(p.g.at(at.0, at.1));
                out.add(
                    Kind::Changed,
                    s,
                    Some(at),
                    format!("{was} stood here before and must stay; now there is {is}."),
                );
            }
        }
    }
    // the same for sheets that are not of this list
    for (s, x) in b.shifts.iter().filter(|x| !old.contains_key(x.0.as_str())) {
        if let Some((o, c)) = x.soft.first() {
            out.add(
                Kind::Changed,
                s,
                Some((x.row(*o), x.col(*c))),
                "a value on this sheet changed; nothing was meant to change here.".into(),
            );
        }
    }
}
