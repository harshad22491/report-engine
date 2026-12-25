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
    Week,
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
        Span::Week => {
            let from = d - chrono::Days::new(d.weekday().num_days_from_monday() as u64);
            format!("the week of {}", from.format("%-d %b %Y"))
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
/// The month a label names, unless it names days of it as well: `Total 1-15 Apr`.
fn month_in(label: &str) -> Option<u32> {
    let w = words(label);
    let days = |w: &String| w.parse::<u32>().is_ok_and(|n| n < 32);
    let i = w.iter().position(|w| month_word(w).is_some())?;
    let year = |j: usize| j == i + 1 && w[j].len() == 2;
    let part = w.iter().enumerate().any(|(j, x)| days(x) && !year(j));
    let half = w.iter().any(|w| {
        matches!(
            w.to_lowercase().as_str(),
            "half" | "week" | "wk" | "fortnight"
        )
    });
    (!part && !half).then(|| month_word(&w[i])).flatten()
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
    side_by_side(b, &old, &now, out);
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
    for s in [
        Span::Year,
        Span::Month,
        Span::Half,
        Span::Ten,
        Span::Week,
        Span::Day,
    ] {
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
/// Every period or name that is over has its total, where it always had one.
fn unfinished(
    b: &Both,
    old: &BTreeMap<&str, Page>,
    now: &BTreeMap<&str, Page>,
    say: Key,
    keys: &[Key],
    out: &mut Faults,
) {
    // where days stand over the columns a line has no day of its own
    let plain = |side: &crate::lines::Side| side.over.is_none();
    // what is over on a page: its last line, and whether a sum takes in its lines and no others
    let over = |p: &Page, k: Key| -> Vec<(u32, bool)> {
        let mut groups: BTreeMap<String, (u32, u32, usize)> = BTreeMap::new();
        for r in p.lines.keys() {
            if let Some(v) = p.key(b, *r, k) {
                let g = groups.entry(v).or_insert((*r, *r, 0));
                *g = (g.0, *r, g.2 + 1);
            }
        }
        let mut v: Vec<_> = groups.into_values().collect();
        v.sort_by_key(|g| g.1);
        v.pop();
        let sums = p.totals();
        let has = |g: &(u32, u32, usize)| {
            sums.iter()
                .any(|(_, _, a, z)| *a <= g.0 && g.1 <= *z && p.lines.range(a..=z).count() == g.2)
        };
        v.iter().map(|g| (g.1, has(g))).collect()
    };
    let always = |k: &Key| {
        let all: Vec<bool> = old
            .iter()
            .filter(|x| plain(&b.plan.sheets[*x.0]))
            .flat_map(|x| over(x.1, *k))
            .map(|x| x.1)
            .collect();
        all.len() > 1 && all.iter().all(|x| *x)
    };
    if !keys.iter().all(always) {
        return;
    }
    for (s, p) in now.iter().filter(|x| plain(b.side(&b.faces[*x.0]))) {
        let bare = |k: &Key| -> BTreeSet<u32> {
            over(p, *k)
                .into_iter()
                .filter(|x| !x.1)
                .map(|x| x.0)
                .collect()
        };
        let sets: Vec<BTreeSet<u32>> = keys.iter().map(bare).collect();
        for r in sets[0]
            .iter()
            .filter(|r| sets.iter().all(|v| v.contains(r)))
        {
            let of = p.key(b, *r, say).unwrap_or_default();
            let text =
                format!("the lines of {of} end here and have no total, as those before them have.");
            out.add(Kind::Total, s, Some((*r, 1)), text);
        }
    }
}
/// “Lines that stand together” is a rule only where no other explains the totals.
fn wide(k: Vec<Key>) -> Vec<Key> {
    let own: Vec<Key> = k.iter().copied().filter(|k| *k != Key::Run).collect();
    if own.is_empty() {
        k
    } else {
        own
    }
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
    // Several may explain the old totals equally well: a total is wrong only when it is wrong for all of them.
    let best: Vec<Key> = match named {
        Some(k) => vec![k],
        None => {
            let of = |k: &Key| votes.get(k).copied().unwrap_or(0);
            let top = keys.iter().map(of).max().unwrap_or(0);
            let ok = |k: &Key| of(k) == top && top * 10 >= all * 6;
            wide(keys.iter().copied().filter(ok).collect())
        }
    };
    if best.is_empty() {
        out.unsure(
            "which lines a new total should add, because the old totals follow no one rule".into(),
        );
    }
    if let Some(k) = best.first().filter(|_| best.iter().all(|k| *k != Key::Run)) {
        unfinished(b, old, now, *k, &best, out);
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
                    let end = p.lines.keys().next_back().copied().unwrap_or(0);
                    // one that stands under all lines, not between them
                    own.is_some_and(|own| p.totals().iter().any(|t| t.1 == *own && t.0 > end))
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
            if shift.is_some_and(|x| !x.mine(c)) {
                continue;
            }
            // the total as it was, if it was there
            let before = shift.and_then(|x| {
                let o = *x.rows.iter().find(|(_, n)| **n == r)?.0;
                let oc = *x.cols.iter().find(|(_, n)| **n == c)?.0;
                old[s].totals().into_iter().find(|t| t.0 == o && t.1 == oc)
            });
            let own: Vec<Key> = match before {
                _ if named.is_some() => best.clone(),
                Some((o, _, a, z)) => {
                    let v = fits.get(&(*s, o, a, z)).cloned().unwrap_or_default();
                    let both: Vec<Key> = best.iter().copied().filter(|k| v.contains(k)).collect();
                    if both.is_empty() {
                        wide(v)
                    } else {
                        both
                    }
                }
                None => best.clone(),
            };
            if own.is_empty() {
                continue;
            }
            let label = p.label(r);
            let title = if label.is_empty() {
                "this total".to_string()
            } else {
                format!("the total “{label}”")
            };
            // on a new sheet every line is new, also a name that only went on to it
            let there = |w: &Who| !face.fresh && matches!(w, Who::Old(_));
            let inside: Vec<(u32, Who)> = p.lines.range(a..=z).map(|(r, w)| (*r, *w)).collect();
            if inside.is_empty() && nested(p, r, c, a, z, &columns) {
                // a sum of totals
                continue;
            }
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
            let mut wrong = vec![];
            for key in own {
                let Some((own, _)) = majority(sayers.iter().filter_map(|r| p.key(b, *r, key)))
                else {
                    wrong.clear();
                    break;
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
                    wrong.push(format!("{title} should add only the lines of {of}, but {range} also takes in {} line(s) {other}, from row {x} on.", more.len()));
                } else if let Some(x) = fewer.first() {
                    wrong.push(format!("{title} should add every line of {of}, but {range} leaves out {} of them, such as row {x}.", fewer.len()));
                } else if !people_nest && nested(p, r, c, a, z, &columns) {
                    wrong.push(format!("{title} counts another total as well: {range}."));
                } else if let (Some(_), Some(m), Key::Date(f, Span::Month)) =
                    (named, month_in(&label), key)
                {
                    let day = b.record(p.lines[&sayers[0]]).cells[f].value.as_date();
                    if day.is_some_and(|d| d.month() != m) {
                        wrong.push(format!("{title} stands under the lines of {of}."));
                    } else {
                        wrong.clear();
                        break;
                    }
                } else {
                    wrong.clear();
                    break;
                }
            }
            if let Some(say) = wrong.into_iter().next() {
                out.add(Kind::Total, s, Some((r, c)), say);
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
/// What a sum of rows of its own column adds up to.
fn adds(p: &Page, col: u32, x: &crate::read::Cell) -> Option<f64> {
    let f = x.f.as_ref()?;
    let p3 = refs::pieces(f);
    let [Piece::Word(a), Piece::Area(r), Piece::Word(z)] = p3.as_slice() else {
        return None;
    };
    let own = r.sheet.is_none() && r.from.col == col && r.last().col == col && r.from.row > 0;
    if !own || !a.eq_ignore_ascii_case("SUM(") || z.as_str() != ")" {
        return None;
    }
    let rows = r.from.row.min(r.last().row)..=r.from.row.max(r.last().row);
    Some(rows.filter_map(|r| p.g.at(r, col).v.num()).sum())
}
/// Sums that stand side by side take in the same rows, where they always did.
fn side_by_side(
    b: &Both,
    old: &BTreeMap<&str, Page>,
    now: &BTreeMap<&str, Page>,
    out: &mut Faults,
) {
    type Row = (u32, Vec<(u32, u32, u32)>);
    let rows = |p: &Page, span: (u32, u32)| -> Vec<Row> {
        let mut by: BTreeMap<u32, Vec<(u32, u32, u32)>> = BTreeMap::new();
        for (r, c, a, z) in p.totals() {
            if (span.0..=span.1).contains(&c) && p.lines.range(a..=z).next().is_some() {
                by.entry(r).or_default().push((c, a, z));
            }
        }
        by.into_iter().filter(|x| x.1.len() > 1).collect()
    };
    let one = |v: &[(u32, u32, u32)]| v.iter().all(|x| (x.1, x.2) == (v[0].1, v[0].2));
    let mut were = old
        .iter()
        .flat_map(|(s, p)| rows(p, b.plan.sheets[*s].span));
    let mut any = false;
    if !were.all(|x| {
        any = true;
        one(&x.1)
    }) || !any
    {
        return;
    }
    for (s, p) in now {
        for (r, v) in rows(p, b.side(&b.faces[*s]).span) {
            if one(&v) {
                continue;
            }
            let usual = majority(v.iter().map(|x| format!("{} to {}", x.1, x.2)));
            let usual = usual.expect("two at least").0;
            for (c, a, z) in v {
                if format!("{a} to {z}") != usual {
                    let say = format!("this total adds rows {a} to {z}, those beside it {usual}.");
                    out.add(Kind::Total, s, Some((r, c)), say);
                }
            }
        }
    }
}
/// The words of a label without its numbers and months: totals of one kind share them.
fn kind_of(label: &str) -> String {
    let w = words(label).into_iter();
    let w = w.map(|w| w.to_lowercase());
    let own = |w: &String| month_word(w).is_none() && w.parse::<u64>().is_err();
    w.filter(own).collect::<Vec<_>>().join(" ")
}
/// Totals and counts that are typed: they equal the sum or the number of the lines now.
fn typed(
    b: &Both,
    old: &BTreeMap<&str, Page>,
    now: &BTreeMap<&str, Page>,
    keys: &[Key],
    out: &mut Faults,
) {
    // the lines a cell outside them speaks of, if it belongs to the one right above it, or below it when none is above
    let above = |p: &Page, r: u32, k: Key| -> Option<Vec<u32>> {
        let near = p.lines.range(..r).next_back();
        let near = *near.or_else(|| p.lines.range(r..).next())?.0;
        let own = p.key(b, near, k)?;
        let mine = |x: &u32| p.key(b, *x, k).as_ref() == Some(&own);
        Some(p.lines.keys().copied().filter(mine).collect())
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
    let near = |a: f64, b: f64| close(a, b) || (a - b).abs() < 0.006;
    // what each old number is the sum of, and how many numbers of a kind of row a rule explains
    let mut means: HashMap<(&str, u32, u32), Vec<(Key, usize)>> = HashMap::new();
    let mut votes: HashMap<String, (usize, HashMap<Key, usize>)> = HashMap::new();
    let mut counts: HashMap<String, Vec<(&str, u32, u32)>> = HashMap::new();
    let dated = |p: &Page, side: &crate::lines::Side, c: u32| {
        let of = side.cols.iter().find(|x| *x.1 == c).map(|x| *x.0);
        let mut v = of
            .into_iter()
            .flat_map(|f| p.lines.values().map(move |w| &b.record(*w).cells[f].value));
        of.is_some_and(|f| b.plan.habits.serial.contains(&f)) || v.any(|v| v.as_date().is_some())
    };
    for (s, p) in old {
        let side = &b.plan.sheets[*s];
        for (r, row) in p.g.rows.iter().filter(|x| !p.lines.contains_key(x.0)) {
            let own = |c: u32| (side.span.0..=side.span.1).contains(&c);
            for (c, x) in row.iter().filter(|x| x.1.typed() && own(*x.0)) {
                match &x.v {
                    V::Num(n) if *n != 0.0 && !dated(p, side, *c) => {
                        let fits = |k: &Key| {
                            let v = above(p, *r, *k)?;
                            near(sum(p, &v, *c), *n).then_some((*k, v.len()))
                        };
                        let good: Vec<(Key, usize)> = keys.iter().filter_map(fits).collect();
                        let v = votes.entry(kind_of(&p.label(*r))).or_default();
                        // a number that no rule explains is another number, not a total
                        v.0 += good.iter().any(|x| x.1 > 1) as usize;
                        for (k, n) in &good {
                            *v.1.entry(*k).or_default() += (*n > 1) as usize;
                        }
                        means.insert((s, *r, *c), good);
                    }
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
    let rules = |label: &str| -> Vec<Key> {
        let Some((all, v)) = votes.get(&kind_of(label)).filter(|x| x.0 > 0) else {
            return vec![];
        };
        let ok = |k: &Key| v.get(k).is_some_and(|n| n * 10 >= all * 9);
        keys.iter().copied().filter(ok).collect()
    };
    let count_keys: HashMap<&String, Vec<Key>> = counts
        .iter()
        .filter(|x| x.1.len() > 1 || x.1[0].2 > 2)
        .map(|(t, v)| {
            let ok = |k: &Key| {
                let hit = v.iter().filter(|(s, r, n)| {
                    above(&old[s], *r, *k).is_some_and(|x| x.len() as u32 == *n)
                });
                hit.count() * 10 >= v.len() * 8
            };
            (t, keys.iter().copied().filter(ok).collect())
        })
        .collect();
    let new = |p: &Page, rows: &[u32]| rows.iter().any(|r| matches!(p.lines[r], Who::New(_)));
    for (s, p) in now {
        let shift = b.shifts.get(*s).filter(|_| old.contains_key(s));
        // the cell of the old file that stands here now
        let was = |r: u32, c: u32| {
            let x = shift?;
            let o = *x.rows.iter().find(|(_, n)| **n == r)?.0;
            let oc = *x.cols.iter().find(|(_, n)| **n == c)?.0;
            Some((o, oc)).filter(|x| !old[s].g.at(x.0, x.1).empty())
        };
        let mut proved: HashSet<(u32, u32)> = HashSet::new();
        for (r, row) in p.g.rows.iter().filter(|x| !p.lines.contains_key(x.0)) {
            for (c, x) in row {
                let before = was(*r, *c);
                if x.v.num().is_some() && dated(p, b.side(&b.faces[*s]), *c) {
                    continue;
                }
                let sum_now = before.is_some_and(|(o, oc)| old[s].g.at(o, oc).typed());
                let sum_now = sum_now || before.is_none() && adds(p, *c, x).is_some();
                if !x.typed() && !sum_now || shift.is_some_and(|x| !x.mine(*c)) {
                    continue;
                }
                let says = adds(p, *c, x).map_or(x.v.clone(), V::Num);
                match &says {
                    V::Num(n) => {
                        let label = p.label(*r);
                        let rules = match &before {
                            Some((o, oc)) => {
                                let own = means.get(&(*s, *o, *oc)).cloned().unwrap_or_default();
                                let of = rules(&label);
                                // that one line is the same number may be chance
                                let sure = |x: &&(Key, usize)| x.1 > 1;
                                let both: Vec<Key> =
                                    own.iter().map(|x| x.0).filter(|k| of.contains(k)).collect();
                                if both.is_empty() {
                                    own.iter().filter(sure).map(|x| x.0).collect()
                                } else {
                                    both
                                }
                            }
                            None => rules(&label),
                        };
                        let mut meant = None;
                        let mut fine = rules.is_empty();
                        for k in wide(rules.clone()) {
                            let Some(rows) = above(p, *r, k) else {
                                fine = true;
                                break;
                            };
                            let want = sum(p, &rows, *c);
                            fine |= near(want, *n) || !new(p, &rows);
                            meant = meant.or(Some(want));
                        }
                        if let (false, Some(want)) = (fine, meant) {
                            let say = format!(
                                "this typed total should be {}, found {}.",
                                plain(want),
                                plain(*n)
                            );
                            out.add(Kind::Total, s, Some((*r, *c)), say);
                        }
                        // a total that began with an amount of its own: it gained what the new lines hold
                        let gained = before.is_some_and(|(o, oc)| {
                            let more = n - old[s].g.at(o, oc).v.num().unwrap_or(f64::NAN);
                            keys.iter().any(|k| {
                                let rows = above(p, *r, *k).unwrap_or_default();
                                let is_new = |r: &u32| matches!(p.lines[r], Who::New(_));
                                let rows: Vec<u32> = rows.into_iter().filter(is_new).collect();
                                !rows.is_empty() && near(sum(p, &rows, *c), more)
                            })
                        });
                        if !rules.is_empty() || gained {
                            proved.insert((*r, *c));
                        }
                    }
                    V::Text(t) => {
                        let (Some(k), Some(n)) = (count_keys.get(&skeleton(t)), one_number(t))
                        else {
                            continue;
                        };
                        let sets: Vec<Vec<u32>> = wide(k.clone())
                            .into_iter()
                            .filter_map(|k| above(p, *r, k))
                            .collect();
                        let Some(rows) = sets.first() else { continue };
                        let fine = |v: &Vec<u32>| v.len() as u32 == n || !new(p, v);
                        // one such text alone may be a name with a number in it
                        let sure = counts[&skeleton(t)].len() > 1
                            || shift.zip(before).is_some_and(|(x, o)| x.soft.contains(&o));
                        if sure && !sets.iter().any(fine) {
                            let say = format!("“{}” should count {} lines.", t.trim(), rows.len());
                            out.add(Kind::Total, s, Some((*r, *c)), say);
                        }
                        proved.insert((*r, *c));
                    }
                    _ => {}
                }
            }
        }
        let Some(x) = shift else { continue };
        for (o, oc) in &x.soft {
            let at = x.at(*o, *oc);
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
                Some(x.at(*o, *c)),
                "a value on this sheet changed; nothing was meant to change here.".into(),
            );
        }
    }
}
