//! The lines that were meant: each under its headings, on its sheet, in its block, once, and to be seen.
use crate::read::{Cell, Grid, V};
use crate::refs;
use crate::same::{ditto, month_word, same, says, show, show_cell, words};
use crate::{name, Both, Faults, Kind, Who};
use chrono::Datelike;
use model::{Layout, Region, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// What the reader says about one old sheet of the list.
#[derive(Clone, Debug, Default)]
pub struct Side {
    /// Row, and the first record on it.
    pub lines: BTreeMap<u32, usize>,
    pub first: u32,
    /// Field and its column. Fields that repeat across are not here.
    pub cols: BTreeMap<usize, u32>,
    /// Row of the heading over each of those columns.
    heads: BTreeMap<usize, u32>,
    /// Groups across: where the day or name stands over a group, and how far each measure is from it.
    across: Option<Across>,
}
#[derive(Clone, Debug)]
struct Across {
    row: u32,
    off: BTreeMap<usize, u32>,
    /// Row with the names of the measures, if there is one, and those names.
    names: Option<(u32, BTreeMap<usize, String>)>,
}
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub sheets: HashMap<String, Side>,
    /// In the order of the list.
    order: Vec<String>,
    /// Fields with a column of their own.
    pub base: Vec<usize>,
    pub measures: Vec<usize>,
    pub across: Option<usize>,
    /// Fields that every old sheet has one value of, and those that change from block to block.
    pub of_sheet: Vec<usize>,
    pub of_block: Vec<usize>,
    /// The column with a block's title, by field, and the way it is known.
    titles: BTreeMap<usize, u32>,
}
/// One sheet of the finished file.
#[derive(Clone, Debug, Default)]
pub struct Face {
    pub fresh: bool,
    pub cols: BTreeMap<usize, u32>,
    pub lines: BTreeMap<u32, Who>,
    /// The old sheet it takes after.
    pub like: String,
    pub first: u32,
    /// The new records it holds, with their rows.
    pub given: Vec<(u32, usize)>,
    /// Cells a meant value went to.
    pub used: HashSet<(u32, u32)>,
}
fn at(s: &str) -> Option<(&str, u32, u32)> {
    let (sheet, cell) = s.rsplit_once('!')?;
    let (r, c) = refs::cell(cell)?;
    Some((sheet, r, c))
}
fn most<T: Ord + Clone>(x: impl IntoIterator<Item = T>) -> Option<(T, f64)> {
    let mut n: BTreeMap<T, usize> = BTreeMap::new();
    let mut all = 0;
    for v in x {
        *n.entry(v).or_default() += 1;
        all += 1;
    }
    n.into_iter()
        .max_by_key(|x| x.1)
        .map(|(v, k)| (v, k as f64 / all as f64))
}
impl Plan {
    pub fn of(region: &Region, before: &crate::read::Workbook) -> Plan {
        let mut p = Plan::default();
        let named: &[String] = match &region.layout {
            Layout::Cross { measures } => measures,
            _ => &[],
        };
        for (i, f) in region.fields.iter().enumerate() {
            if !f.derived && named.contains(&f.heading) {
                p.measures.push(i);
            } else if !f.derived {
                p.base.push(i);
            } else if !named.is_empty() && !f.letter.is_empty() && p.across.is_none() {
                p.across = Some(i);
            }
        }
        let mut cols: HashMap<(String, usize), Vec<u32>> = HashMap::new();
        let mut groups: HashMap<String, Vec<(usize, u32, usize)>> = HashMap::new();
        let mut seen: HashMap<(String, usize), BTreeSet<String>> = HashMap::new();
        for (n, r) in region.rows.iter().enumerate() {
            let places: Vec<_> = r.cells.iter().map(|c| at(&c.at)).collect();
            let sheet = places.iter().flatten().next().map(|x| x.0);
            let row = most(places.iter().flatten().map(|x| x.1)).map(|x| x.0);
            let (Some(sheet), Some(row)) = (sheet, row) else {
                continue;
            };
            if !p.sheets.contains_key(sheet) {
                p.order.push(sheet.into());
            }
            let side = p.sheets.entry(sheet.into()).or_default();
            side.lines.entry(row).or_insert(n);
            for (i, x) in places.iter().enumerate() {
                match x {
                    Some((_, _, c)) if p.measures.contains(&i) => {
                        groups.entry(sheet.into()).or_default().push((i, *c, n));
                    }
                    Some((_, _, c)) => cols.entry((sheet.into(), i)).or_default().push(*c),
                    None if region.fields[i].derived && Some(i) != p.across => {
                        seen.entry((sheet.into(), i))
                            .or_default()
                            .insert(plainly(&r.cells[i].value));
                    }
                    None => {}
                }
            }
        }
        for i in
            (0..region.fields.len()).filter(|i| region.fields[*i].derived && Some(*i) != p.across)
        {
            let one = p
                .order
                .iter()
                .all(|s| seen.get(&(s.clone(), i)).is_none_or(|v| v.len() < 2));
            if one {
                &mut p.of_sheet
            } else {
                &mut p.of_block
            }
            .push(i);
        }
        for ((sheet, i), v) in cols {
            let c = most(v).expect("never empty").0;
            p.sheets
                .get_mut(&sheet)
                .expect("just made")
                .cols
                .insert(i, c);
        }
        for (sheet, side) in &mut p.sheets {
            side.first = *side.lines.keys().next().expect("a side has a line");
            let Some(g) = before.sheet(sheet) else {
                continue;
            };
            for (i, c) in &side.cols {
                let over = (1..side.first).rev().find(|r| g.at(*r, *c).typed());
                if let Some(r) = over {
                    side.heads.insert(*i, r);
                }
            }
            if let (Some(a), Some(v)) = (p.across, groups.get(sheet)) {
                side.across = Across::learn(region, g, side.first, a, v);
            }
        }
        p.titles = p.learn_titles(region, before);
        p
    }
    fn learn_titles(
        &self,
        region: &Region,
        before: &crate::read::Workbook,
    ) -> BTreeMap<usize, u32> {
        let mut out = BTreeMap::new();
        for f in &self.of_block {
            let mut votes: BTreeMap<u32, usize> = BTreeMap::new();
            let mut all = 0;
            for (sheet, side) in &self.sheets {
                let Some(g) = before.sheet(sheet) else {
                    continue;
                };
                let rows: BTreeSet<u32> = side.lines.keys().copied().collect();
                let step = (rows.len() / 100).max(1);
                for (row, n) in side.lines.iter().step_by(step) {
                    let v = &region.rows[*n].cells[*f].value;
                    if v.is_blank() {
                        continue;
                    }
                    all += 1;
                    for c in 1..=12 {
                        if title(g, &rows, *row, c, v) == Some(true) {
                            *votes.entry(c).or_default() += 1;
                        }
                    }
                }
            }
            if let Some((c, n)) = votes
                .into_iter()
                .max_by_key(|x| (x.1, std::cmp::Reverse(x.0)))
            {
                if all > 0 && n as f64 >= 0.9 * all as f64 {
                    out.insert(*f, c);
                }
            }
        }
        out
    }
}
/// The nearest cell over a line, outside the lines, that reads as the same kind of thing as `v`: does it say `v`?
fn title(g: &Grid, lines: &BTreeSet<u32>, row: u32, col: u32, v: &Value) -> Option<bool> {
    for (r, cells) in g.rows.range(..row).rev() {
        if lines.contains(r) {
            continue;
        }
        let Some(c) = cells.get(&col).filter(|c| !c.v.blank()) else {
            continue;
        };
        let dated = match &c.v {
            V::Text(t) => !crate::same::dates_in(t).is_empty(),
            V::Num(n) => (20000.0..80000.0).contains(n),
            _ => false,
        };
        if v.as_date().is_none() || dated {
            return Some(says(c, v));
        }
    }
    None
}
impl Across {
    fn learn(
        region: &Region,
        g: &Grid,
        first: u32,
        a: usize,
        v: &[(usize, u32, usize)],
    ) -> Option<Self> {
        // a few hundred are enough to know the pattern
        let step = (v.len() / 1500).max(1);
        let mut votes = vec![];
        let sample: Vec<_> = v.iter().filter(|x| x.2 % step == 0).collect();
        for (m, c, n) in &sample {
            let day = &region.rows[*n].cells[a].value;
            let from = c.saturating_sub(40).max(1);
            let near = (from..=*c).rev().find_map(|x| {
                (1..first)
                    .rev()
                    .find(|r| says(g.at(*r, x), day))
                    .map(|r| (r, x))
            });
            if let Some((r, x)) = near {
                votes.push((r, *m, c - x));
            }
        }
        let row = most(votes.iter().map(|x| x.0))?.0;
        votes.retain(|x| x.0 == row);
        if (votes.len() as f64) < 0.8 * sample.len() as f64 {
            return None;
        }
        let ms: BTreeSet<usize> = v.iter().map(|x| x.0).collect();
        let mut off = BTreeMap::new();
        for m in &ms {
            off.insert(*m, most(votes.iter().filter(|x| x.1 == *m).map(|x| x.2))?.0);
        }
        let names = (ms.len() > 1).then(|| {
            (row + 1..first).rev().find_map(|r| {
                let n: BTreeMap<usize, String> = ms
                    .iter()
                    .filter_map(|m| {
                        let texts = v.iter().filter(|x| x.0 == *m).map(|x| said(g.at(r, x.1)));
                        most(texts)
                            .filter(|x| x.1 > 0.8 && !x.0.is_empty())
                            .map(|x| (*m, x.0))
                    })
                    .collect();
                (n.len() == ms.len()).then_some((r, n))
            })
        });
        Some(Across {
            row,
            off,
            names: names.flatten(),
        })
    }
}
/// A period or name to compare and to say, whichever type it was read as.
fn plainly(v: &Value) -> String {
    show(v).trim_matches(|c| c == '“' || c == '”').to_string()
}
fn said(c: &Cell) -> String {
    match &c.v {
        V::Text(t) => t
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase(),
        V::None => String::new(),
        _ => show_cell(c),
    }
}

pub fn place(b: &mut Both, out: &mut Faults) {
    faces(b, out);
    assign(b, out);
    extra(b, out);
    where_they_belong(b, out);
    seen(b, out);
}
/// The sheets of the list in the finished file, with the column of every field.
fn faces(b: &mut Both, out: &mut Faults) {
    for (sheet, side) in &b.plan.sheets {
        let Some(s) = b.shifts.get(sheet) else {
            continue;
        };
        b.faces.insert(
            sheet.clone(),
            Face {
                fresh: false,
                cols: side.cols.iter().map(|(f, c)| (*f, s.col(*c))).collect(),
                lines: side
                    .lines
                    .iter()
                    .map(|(r, n)| (s.row(*r), Who::Old(*n)))
                    .collect(),
                like: sheet.clone(),
                first: s.row(side.first),
                ..Face::default()
            },
        );
    }
    for g in &b.after.sheets {
        if b.before.sheet(&g.name).is_some() {
            continue;
        }
        // The old sheet whose headings it has; of several the last.
        let score = |sheet: &String| {
            let (side, old) = (&b.plan.sheets[sheet], b.before.sheet(sheet));
            let hit = side.heads.iter().filter(|(f, r)| {
                let c = side.cols[f];
                old.is_some_and(|o| said(o.at(**r, c)) == said(g.at(**r, c)))
            });
            hit.count()
        };
        let like = b
            .plan
            .order
            .iter()
            .enumerate()
            .max_by_key(|(i, s)| (score(s), *i));
        let Some((_, like)) = like else { continue };
        let side = &b.plan.sheets[like];
        let old = b.before.sheet(like).expect("in the plan");
        for (f, r) in &side.heads {
            let c = side.cols[f];
            let (want, have) = (old.at(*r, c), g.at(*r, c));
            let moving = |c: &Cell| c.f.is_some() || said(c).chars().any(|c| c.is_ascii_digit());
            if said(want) != said(have) && !moving(want) {
                out.add(
                    Kind::Value,
                    &g.name,
                    Some((*r, c)),
                    format!(
                        "the heading {} is expected here, found {}.",
                        show_cell(want),
                        show_cell(have)
                    ),
                );
            }
        }
        let lines = if b.plan.across.is_some() {
            standing(b, side, old, g)
        } else {
            BTreeMap::new()
        };
        b.faces.insert(
            g.name.clone(),
            Face {
                fresh: true,
                cols: side.cols.clone(),
                lines,
                like: like.clone(),
                first: side.first,
                ..Face::default()
            },
        );
    }
}
/// The names down the side of a sheet with days across go on to the next one, each once, whether they have values or not.
fn standing(b: &Both, side: &Side, old: &Grid, new: &Grid) -> BTreeMap<u32, Who> {
    let texts = |g: &Grid, r: u32| -> Vec<String> {
        let c = b.plan.base.iter().filter_map(|f| side.cols.get(f));
        c.map(|c| said(g.at(r, *c))).collect()
    };
    let mut left: Vec<(usize, Vec<String>)> = side
        .lines
        .iter()
        .map(|(r, n)| (*n, texts(old, *r)))
        .collect();
    let mut out = BTreeMap::new();
    for r in new.rows.range(side.first.min(new.end())..).map(|x| *x.0) {
        let own = texts(new, r);
        let full = own.iter().filter(|t| !t.is_empty()).count();
        let like = |x: &(usize, Vec<String>)| {
            x.1.iter()
                .zip(&own)
                .filter(|(a, z)| a == z && !a.is_empty())
                .count()
        };
        // a number that is carried forward may be another one now
        let best = left
            .iter()
            .enumerate()
            .max_by_key(|(i, x)| (like(x), std::cmp::Reverse(*i)))
            .map(|(i, x)| (i, like(x)));
        if let Some((i, _)) = best.filter(|x| full > 0 && x.1 > 0 && 3 * x.1 >= 2 * full) {
            out.insert(r, Who::Old(left.remove(i).0));
        }
    }
    out
}
impl Both<'_> {
    pub fn side(&self, face: &Face) -> &Side {
        &self.plan.sheets[&face.like]
    }
    /// Is there a column headed with this very day or name?
    fn exact(&self, sheet: &str, day: &Value) -> bool {
        let at = self.group(sheet, day);
        at.is_some_and(|(r, c)| same(day, &self.grid(sheet).at(r, c).v))
    }
    /// The column of a measure for the day or name of a record.
    fn group(&self, sheet: &str, day: &Value) -> Option<(u32, u32)> {
        let face = &self.faces[sheet];
        let a = self.side(face).across.as_ref()?;
        let row = if face.fresh {
            a.row
        } else {
            self.shifts[sheet].row(a.row)
        };
        let cells = self.grid(sheet).rows.get(&row)?;
        let hit = |exact: bool| {
            cells
                .iter()
                .find(|(_, c)| if exact { same(day, &c.v) } else { says(c, day) })
                .map(|(c, _)| (row, *c))
        };
        hit(true).or_else(|| hit(false))
    }
}
/// Does the cell hold what was meant?
fn holds(g: &Grid, face: &Face, row: u32, col: u32, want: &Value) -> bool {
    let c = g.at(row, col);
    if want.is_blank() {
        return c.f.is_some() || c.v.blank();
    }
    if same(want, &c.v) {
        return true;
    }
    if !ditto(&c.v) {
        return false;
    }
    let above = face.lines.range(..row).rev().map(|(r, _)| g.at(*r, col));
    let mut above = above.skip_while(|c| ditto(&c.v));
    above.next().is_some_and(|c| same(want, &c.v))
}
fn assign(b: &mut Both, out: &mut Faults) {
    let sheets: Vec<String> = b.faces.keys().cloned().collect();
    // Rows a new line can stand on, by sheet, those nobody took yet.
    let mut free: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    for s in &sheets {
        let face = &b.faces[s];
        let g = b.grid(s);
        let rows = g.rows.range(face.first.min(g.end())..).map(|x| *x.0);
        free.insert(
            s.clone(),
            rows.filter(|r| !face.lines.contains_key(r)).collect(),
        );
    }
    let across = b.plan.across;
    let mut last: Option<(String, u32)> = None;
    let new = b.new;
    for (n, rec) in new.iter().enumerate() {
        let val = |f: usize| rec.cells.get(f).map_or(&Value::Null, |c| &c.value);
        if rec.cells.iter().all(|c| c.value.is_blank()) {
            continue;
        }
        let homes: Vec<&String> = home(b, n, &sheets);
        let misses = |s: &str, r: u32| -> Vec<usize> {
            let (face, g) = (&b.faces[s], b.grid(s));
            let miss = |f: &&usize| {
                !face
                    .cols
                    .get(f)
                    .map_or(val(**f).is_blank(), |c| holds(g, face, r, *c, val(**f)))
            };
            b.plan.base.iter().filter(miss).copied().collect()
        };
        let fits = |s: &str, r: u32| {
            let (face, g) = (&b.faces[s], b.grid(s));
            b.plan.base.iter().all(|f| {
                face.cols
                    .get(f)
                    .map_or(val(*f).is_blank(), |c| holds(g, face, r, *c, val(*f)))
            })
        };
        // The line under the last one first: that is where it nearly always is.
        let mut found: Option<(String, u32)> = None;
        if across.is_none() {
            if let Some((s, r)) = &last {
                let next = free[s].range(r + 1..).take(6).find(|r| fits(s, **r));
                found = next
                    .map(|r| (s.clone(), *r))
                    .filter(|(s, _)| homes.contains(&s));
            }
            for s in &homes {
                found = found.or_else(|| {
                    free[*s]
                        .iter()
                        .find(|r| fits(s, **r))
                        .map(|r| ((*s).clone(), *r))
                });
            }
            // A line people had begun and that is whole now.
            for s in &homes {
                let old = |x: &(&u32, &Who)| matches!(x.1, Who::Old(_)) && fits(s, *x.0);
                found = found.or_else(|| {
                    b.faces[*s]
                        .lines
                        .iter()
                        .find(old)
                        .map(|x| ((*s).clone(), *x.0))
                });
            }
        } else {
            let known = b.plan.base.iter().filter(|f| !val(**f).is_blank()).count();
            for s in &homes {
                let rows = b.faces[*s].lines.keys().chain(&free[*s]);
                let best = rows
                    .map(|r| {
                        let wrong = misses(s, *r)
                            .iter()
                            .filter(|f| !val(**f).is_blank())
                            .count();
                        (wrong, measured(b, s, *r, n), *r)
                    })
                    .min();
                // Words about a row that is already there may differ; they are the people's own.
                if let Some((_, _, r)) = best.filter(|x| 2 * x.0 < known.max(1)) {
                    found = found.or(Some(((*s).clone(), r)));
                }
            }
        }
        let Some((s, r)) = found else {
            missing(b, n, &homes, &free, out);
            continue;
        };
        if let Some(a) = across {
            measures(b, &s, r, n, val(a), out);
        }
        if let Some(x) = free.get_mut(&s) {
            x.remove(&r);
        }
        let face = b.faces.get_mut(&s).expect("a sheet of the list");
        let cols: Vec<u32> = face.cols.values().copied().collect();
        face.used.extend(cols.into_iter().map(|c| (r, c)));
        face.given.push((r, n));
        face.lines.entry(r).or_insert(Who::New(n));
        last = Some((s, r));
    }
}
/// How many measures of a record are not on this row.
fn measured(b: &Both, sheet: &str, row: u32, n: usize) -> usize {
    let (Some(a), face) = (b.plan.across, &b.faces[sheet]) else {
        return 0;
    };
    let Some((_, start)) = b.group(sheet, &b.new[n].cells[a].value) else {
        return b.plan.measures.len();
    };
    let Some(x) = b.side(face).across.as_ref() else {
        return 0;
    };
    let miss = |(m, off): &(&usize, &u32)| {
        !holds(
            b.grid(sheet),
            face,
            row,
            start + **off,
            &b.new[n].cells[**m].value,
        )
    };
    x.off.iter().filter(miss).count()
}
fn measures(b: &mut Both, s: &str, r: u32, n: usize, day: &Value, out: &mut Faults) {
    let face = &b.faces[s];
    let Some(x) = b.side(face).across.clone() else {
        let say = "it could not be read where the days or names stand over the columns, so the new values could not be compared.";
        out.add(Kind::File, s, None, say.into());
        return;
    };
    let Some((top, start)) = b.group(s, day) else {
        let say = format!("no column is headed {}; its values are missing.", show(day));
        out.add(Kind::Value, s, None, say);
        return;
    };
    let g = b.grid(s);
    let mut used = vec![];
    for (m, off) in &x.off {
        let (c, want) = (start + off, &b.new[n].cells[*m].value);
        used.push((r, c));
        if let Some((row, names)) = &x.names {
            let row = if face.fresh {
                *row
            } else {
                b.shifts[s].row(*row)
            };
            if said(g.at(row, c)) != names[m] {
                let say = format!(
                    "the heading “{}” of {} is expected here, found {}.",
                    b.region.fields[*m].heading,
                    show(day),
                    show_cell(g.at(row, c))
                );
                out.add(Kind::Value, s, Some((row, c)), say);
            }
        }
        if !holds(g, face, r, c, want) {
            let say = format!(
                "“{}” of {} should be {}, found {}.",
                b.region.fields[*m].heading,
                show(day),
                show(want),
                show_cell(g.at(r, c))
            );
            out.add(Kind::Value, s, Some((r, c)), say);
        }
    }
    used.push((top, start));
    b.faces.get_mut(s).expect("just read").used.extend(used);
}
/// The sheets a new line may stand on: the old sheet of its period, or else the new ones.
fn home<'s>(b: &Both, n: usize, sheets: &'s [String]) -> Vec<&'s String> {
    let of = |f: usize| plainly(&b.new[n].cells[f].value);
    let old: Vec<&String> = sheets
        .iter()
        .filter(|s| !b.faces[*s].fresh)
        .filter(|s| {
            let first = b.side(&b.faces[*s]).lines.values().next();
            let same = |f: &usize| {
                first.is_some_and(|r| plainly(&b.region.rows[*r].cells[*f].value) == of(*f))
            };
            !b.plan.of_sheet.is_empty() && b.plan.of_sheet.iter().all(same)
        })
        .collect();
    if !old.is_empty() {
        return old;
    }
    if let Some(m) = monthly(b) {
        // days across: the sheet is known by its month
        let mine = b.new[n].cells[m]
            .value
            .as_date()
            .map(|d| (d.year(), d.month()));
        let old: Vec<&String> = sheets
            .iter()
            .filter(|s| !b.faces[*s].fresh)
            .filter(|s| {
                let day = |r: &usize| b.region.rows[*r].cells[m].value.as_date();
                let first = b.side(&b.faces[*s]).lines.values().find_map(day);
                first.map(|d| (d.year(), d.month())) == mine
            })
            .collect();
        if !old.is_empty() {
            return old;
        }
    }
    let mut fresh: Vec<&String> = sheets.iter().filter(|s| b.faces[*s].fresh).collect();
    if let Some(a) = b.plan.across {
        let day = &b.new[n].cells[a].value;
        if fresh.iter().any(|s| b.exact(s, day)) {
            fresh.retain(|s| b.exact(s, day));
        }
    }
    if b.plan.of_sheet.is_empty() && monthly(b).is_none() || fresh.is_empty() {
        return sheets.iter().collect();
    }
    fresh
}
/// The day over the columns, when every sheet holds one month of them.
fn monthly(b: &Both) -> Option<usize> {
    let a = b.plan.across.filter(|_| b.plan.sheets.len() > 1)?;
    let mut months: HashMap<&str, BTreeSet<(i32, u32)>> = HashMap::new();
    for r in &b.region.rows {
        let d = r.cells[a].value.as_date()?;
        let s = r.cells.iter().find_map(|c| at(&c.at))?.0;
        months.entry(s).or_default().insert((d.year(), d.month()));
    }
    let all: BTreeSet<_> = months.values().flatten().collect();
    (months.values().all(|m| m.len() == 1) && all.len() == months.len()).then_some(a)
}
/// The line was not found: say what is nearest to it.
fn missing(
    b: &Both,
    n: usize,
    homes: &[&String],
    free: &BTreeMap<String, BTreeSet<u32>>,
    out: &mut Faults,
) {
    let rec = &b.new[n];
    let known: Vec<usize> = b
        .plan
        .base
        .iter()
        .copied()
        .filter(|f| !rec.cells[*f].value.is_blank())
        .collect();
    let mut best: Option<(usize, &String, u32)> = None;
    for s in homes {
        let (face, g) = (&b.faces[*s], b.grid(s));
        for r in &free[*s] {
            let ok = |f: &&usize| {
                face.cols
                    .get(f)
                    .is_some_and(|c| holds(g, face, *r, *c, &rec.cells[**f].value))
            };
            let hit = known.iter().filter(ok).count();
            if hit > best.map_or(0, |x| x.0) {
                best = Some((hit, s, *r));
            }
        }
    }
    let who: Vec<String> = known
        .iter()
        .take(3)
        .map(|f| show(&rec.cells[*f].value))
        .collect();
    let who = who.join(", ");
    match best.filter(|x| 3 * x.0 >= known.len()) {
        Some((_, s, r)) => {
            let (face, g) = (&b.faces[s], b.grid(s));
            for f in &b.plan.base {
                let want = &rec.cells[*f].value;
                let head = &b.region.fields[*f].heading;
                let Some(c) = face.cols.get(f) else {
                    if !want.is_blank() {
                        out.add(Kind::Value, s, None, format!("there is no column “{head}”, so {} of the line {who} has no place.", show(want)));
                    }
                    continue;
                };
                if !holds(g, face, r, *c, want) {
                    out.add(
                        Kind::Value,
                        s,
                        Some((r, *c)),
                        format!(
                            "“{head}” of the line {who} should be {}, found {}.",
                            show(want),
                            show_cell(g.at(r, *c))
                        ),
                    );
                }
            }
        }
        None => {
            let s = homes.first().map_or("", |s| s.as_str());
            out.add(Kind::Line, s, None, format!("the line {who} is missing."));
        }
    }
}
/// Rows and values that nobody meant.
fn extra(b: &Both, out: &mut Faults) {
    for (s, face) in &b.faces {
        let g = b.grid(s);
        let side = b.side(face);
        let old = b.before.sheet(&face.like).expect("in the plan");
        let base: BTreeSet<u32> = face.cols.values().copied().collect();
        let came: HashMap<u32, u32> = match b.shifts.get(s) {
            Some(x) => x.rows.iter().map(|(o, n)| (*n, *o)).collect(),
            None => HashMap::new(),
        };
        let back: HashMap<u32, u32> = match b.shifts.get(s) {
            Some(x) => x.cols.iter().map(|(o, n)| (*n, *o)).collect(),
            None => HashMap::new(),
        };
        let filled = |r: &u32| {
            base.iter()
                .filter(|c| old.at(*r, back.get(c).copied().unwrap_or(**c)).typed())
                .count()
        };
        let typical =
            side.lines.keys().map(filled).sum::<usize>() as f64 / side.lines.len().max(1) as f64;
        // texts that stand in rows outside the lines of the old sheet: headings, titles, words beside totals
        let mut around: HashSet<String> = HashSet::new();
        for (_, cells) in old.rows.iter().filter(|x| !side.lines.contains_key(x.0)) {
            around.extend(
                cells
                    .values()
                    .filter(|c| c.typed())
                    .map(|c| crate::align::skeleton(&said(c))),
            );
        }
        for (r, cells) in g.rows.range(face.first.min(g.end())..) {
            if let Some(o) = came.get(r) {
                // a row that was there: only the values that were meant may be added
                for (c, x) in cells
                    .iter()
                    .filter(|(c, x)| x.typed() && !face.used.contains(&(*r, **c)))
                {
                    let was = back.get(c).map(|c| old.at(*o, *c));
                    if was.is_none_or(Cell::empty) && side.lines.contains_key(o) {
                        out.add(
                            Kind::Value,
                            s,
                            Some((*r, *c)),
                            format!("{} was not meant to be here.", show_cell(x)),
                        );
                    }
                }
                continue;
            }
            if face.lines.contains_key(r) {
                continue;
            }
            let own: Vec<_> = cells
                .iter()
                .filter(|(c, x)| x.typed() && base.contains(c))
                .collect();
            let strange = own
                .iter()
                .filter(|(_, x)| matches!(&x.v, V::Text(t) if !around.contains(&crate::align::skeleton(&said(x))) && t.trim().len() > 1))
                .count();
            let full = own.len() as f64 >= 0.6 * typical && own.len() >= 2;
            if strange >= 1 && full || strange >= 2 && own.len() >= 3 {
                let (c, _) = own[0];
                let what: Vec<String> = own.iter().take(3).map(|(_, x)| show_cell(x)).collect();
                out.add(
                    Kind::Line,
                    s,
                    Some((*r, *c)),
                    format!("a line nobody meant stands here: {}.", what.join(", ")),
                );
            }
        }
    }
}
fn where_they_belong(b: &Both, out: &mut Faults) {
    // Which words of a sheet's name tell its period, learned from the old names.
    let period = b.plan.of_sheet.iter().copied().find(|f| {
        b.region
            .rows
            .first()
            .is_some_and(|r| r.cells[*f].value.as_date().is_some())
    });
    let period = period.or_else(|| monthly(b));
    let tells = |name: &str, d: chrono::NaiveDate| {
        let w = words(name);
        let month = w
            .iter()
            .any(|w| month_word(w) == Some(d.month()) || w.parse() == Ok(d.month()));
        let named = w
            .iter()
            .any(|w| month_word(w).is_some_and(|m| m != d.month()));
        let year = w
            .iter()
            .any(|w| w.parse() == Ok(d.year()) || w.parse() == Ok(d.year() % 100));
        (month && !named, year)
    };
    let day_of = |w: &Who, f: usize| b.record(*w).cells[f].value.as_date();
    let mut good = (0, 0, 0);
    if let Some(f) = period {
        for (s, side) in &b.plan.sheets {
            if let Some(d) = side.lines.values().find_map(|r| day_of(&Who::Old(*r), f)) {
                let t = tells(s, d);
                good = (good.0 + 1, good.1 + t.0 as usize, good.2 + t.1 as usize);
            }
        }
    }
    let mut taken: HashMap<String, String> = HashMap::new();
    for (s, face) in &b.faces {
        let first = match face.lines.values().next() {
            Some(w) if !face.fresh => *w,
            _ => face.given.first().map_or(Who::Old(0), |x| Who::New(x.1)),
        };
        for (r, n) in &face.given {
            for f in &b.plan.of_sheet {
                let v = plainly(&b.new[*n].cells[*f].value);
                let key = format!("{f} {v}");
                let want = plainly(&b.record(first).cells[*f].value);
                if v != want {
                    let say = format!("this line belongs to {v}, but the sheet is that of {want}.");
                    out.add(Kind::Place, s, Some((*r, 1)), say);
                } else if face.fresh && b.plan.of_sheet.len() == 1 {
                    let other = taken.entry(key).or_insert_with(|| s.clone());
                    if other != s {
                        out.add(
                            Kind::Place,
                            s,
                            None,
                            format!("there are two sheets for {v}: this one and “{other}”."),
                        );
                    }
                }
            }
        }
        if !face.fresh {
            continue;
        }
        if face.given.is_empty() {
            out.add(
                Kind::Place,
                s,
                None,
                "this new sheet holds none of the new lines.".into(),
            );
        }
        if let Some(d) =
            period.and_then(|f| face.given.iter().find_map(|x| day_of(&Who::New(x.1), f)))
        {
            let t = tells(s, d);
            if (good.1 == good.0 && !t.0) || (good.2 == good.0 && !t.1) {
                let say = format!(
                    "the name of this new sheet does not say {}, the month of its lines.",
                    d.format("%B %Y")
                );
                out.add(Kind::Place, s, None, say);
            }
        }
    }
    for f in b
        .plan
        .of_block
        .iter()
        .filter(|f| !b.plan.titles.contains_key(f))
    {
        let head = &b.region.fields[*f].heading;
        out.unsure.push(format!(
            "whether the new lines stand under the right title ({head})"
        ));
    }
    for (f, c) in &b.plan.titles {
        for (s, face) in &b.faces {
            let g = b.grid(s);
            let rows: BTreeSet<u32> = face.lines.keys().copied().collect();
            for (r, w) in face.lines.iter().filter(|x| matches!(x.1, Who::New(_))) {
                let v = &b.record(*w).cells[*f].value;
                if !v.is_blank() && title(g, &rows, *r, *c, v) != Some(true) {
                    let say = format!("this line belongs under the title for {}, but the title above it says something else.", show(v));
                    out.add(Kind::Place, s, Some((*r, 1)), say);
                }
            }
        }
    }
}
/// Nothing that was meant is out of sight.
fn seen(b: &Both, out: &mut Faults) {
    for (s, face) in &b.faces {
        let g = b.grid(s);
        for (r, w) in &face.lines {
            if matches!(w, Who::Old(_)) && !face.used.iter().any(|x| x.0 == *r) {
                continue;
            }
            if g.hidden.contains(r) {
                out.add(
                    Kind::Hidden,
                    s,
                    Some((*r, 1)),
                    "a new line stands in a hidden row.".into(),
                );
            }
        }
        for (r, c) in &face.used {
            let x = g.at(*r, *c);
            if x.empty() {
                continue;
            }
            if let Some(m) = g.under(*r, *c) {
                if g.at(m[0], m[1]).v != x.v {
                    let say = format!(
                        "{} is hidden under the merged cell {}:{}.",
                        show_cell(x),
                        name(m[0], m[1]),
                        name(m[2], m[3])
                    );
                    out.add(Kind::Hidden, s, Some((*r, *c)), say);
                }
            }
        }
    }
}
/// A pattern without its columns.
fn free(p: &str) -> String {
    let mut out = String::new();
    let mut skip = false;
    for c in p.chars() {
        skip = c == 'C' || skip && (c.is_ascii_digit() || c == '-' || c == '$');
        out.push(if c == 'C' || !skip { c } else { '_' });
    }
    out.replace('_', "")
}
/// On a new sheet with days across: the old column every used column takes after, and those that stand behind the days.
fn repeated(b: &Both, face: &Face, g: &Grid) -> (BTreeMap<u32, u32>, HashSet<u32>) {
    let side = b.side(face);
    let old = b.before.sheet(&face.like).expect("in the plan");
    let Some(a) = &side.across else {
        return (BTreeMap::new(), HashSet::new());
    };
    let mut back: BTreeMap<u32, u32> = side.cols.values().map(|c| (*c, *c)).collect();
    let mut loose = HashSet::new();
    // any group of the old sheet will do: they are alike
    let one = b.region.rows.iter().find_map(|r| {
        let own: Vec<_> = b
            .plan
            .measures
            .iter()
            .filter_map(|m| Some((*m, at(&r.cells[*m].at)?)))
            .collect();
        own.iter()
            .all(|x| x.1 .0 == face.like)
            .then_some(own)
            .filter(|v| !v.is_empty())
    });
    let starts: BTreeSet<u32> = face
        .used
        .iter()
        .filter(|x| x.0 == a.row)
        .map(|x| x.1)
        .collect();
    for (m, (_, _, c)) in one.into_iter().flatten() {
        if let Some(off) = a.off.get(&m) {
            back.extend(starts.iter().map(|s| (s + off, c)));
        }
    }
    let head = |g: &Grid, c: u32| {
        (1..side.first)
            .rev()
            .map(|r| said(g.at(r, c)))
            .find(|t| !t.is_empty())
    };
    let last = b
        .region
        .rows
        .iter()
        .flat_map(|r| b.plan.measures.iter().filter_map(|m| at(&r.cells[*m].at)));
    let last = last
        .filter(|x| x.0 == face.like)
        .map(|x| x.2)
        .max()
        .unwrap_or(0);
    for c in last + 1..=last + 60 {
        let Some(h) = head(old, c) else { continue };
        if let Some(n) = (1..=last + 60)
            .rev()
            .find(|n| head(g, *n).as_ref() == Some(&h))
        {
            back.insert(n, c);
            loose.insert(n);
        }
    }
    (back, loose)
}
/// Formulas of the new lines have the pattern of the lines above.
pub fn patterns(b: &Both, out: &mut Faults) {
    // by sheet and column of the old book: every pattern, and the last lines with and without one
    struct Seen {
        all: HashSet<String>,
        last: Vec<bool>,
        sample: String,
    }
    let mut seen: HashMap<(&str, u32), Seen> = HashMap::new();
    for (s, side) in &b.plan.sheets {
        let Some(g) = b.before.sheet(s) else { continue };
        let width: BTreeSet<u32> = side
            .lines
            .keys()
            .filter_map(|r| g.rows.get(r))
            .flat_map(|r| r.keys().copied())
            .collect();
        for c in width {
            let mut x = Seen {
                all: HashSet::new(),
                last: vec![],
                sample: String::new(),
            };
            for r in side.lines.keys() {
                let cell = g.at(*r, c);
                if let Some(f) = cell.f.as_ref().filter(|f| !f.is_empty()) {
                    x.all.insert(refs::pattern(f, *r, c));
                    x.sample = f.clone();
                }
                x.last.push(cell.f.is_some());
            }
            let n = x.last.len();
            x.last.drain(..n.saturating_sub(20));
            if !x.all.is_empty() {
                seen.insert((s.as_str(), c), x);
            }
        }
    }
    // the same field on any sheet
    let mut by_field: HashMap<usize, HashSet<&String>> = HashMap::new();
    for (s, side) in &b.plan.sheets {
        for (f, c) in &side.cols {
            if let Some(x) = seen.get(&(s.as_str(), *c)) {
                by_field.entry(*f).or_default().extend(&x.all);
            }
        }
    }
    for (s, face) in &b.faces {
        let g = b.grid(s);
        let back: BTreeMap<u32, u32> = match b.shifts.get(s) {
            Some(x) => x.cols.iter().map(|(o, n)| (*n, *o)).collect(),
            None => (1..=400).map(|c| (c, c)).collect(),
        };
        let field: HashMap<u32, usize> = face.cols.iter().map(|(f, c)| (*c, *f)).collect();
        let (back, loose) = if face.fresh && b.plan.across.is_some() {
            repeated(b, face, g)
        } else {
            (back, HashSet::new())
        };
        let before = b.before.sheet(&face.like).expect("in the plan");
        let was: HashMap<usize, u32> = b.side(face).lines.iter().map(|(r, n)| (*n, *r)).collect();
        for (r, w) in face
            .lines
            .iter()
            .filter(|x| face.fresh || matches!(x.1, Who::New(_)))
        {
            for (c, old) in &back {
                let Some(x) = seen.get(&(face.like.as_str(), *old)) else {
                    continue;
                };
                let f = field.get(c);
                let given = f.is_some_and(|f| !b.record(*w).cells[*f].value.is_blank());
                let cell = g.at(*r, *c);
                let head = f.map_or(String::new(), |f| {
                    format!(" “{}”", b.region.fields[*f].heading)
                });
                match &cell.f {
                    Some(own) if loose.contains(c) => {
                        // it moves with the number of days; what it takes in must hold all of them
                        let days = face
                            .used
                            .iter()
                            .filter(|x| x.0 == *r && !field.contains_key(&x.1))
                            .map(|x| x.1);
                        let (from, to) = (days.clone().min(), days.max());
                        let short = refs::pieces(own).iter().any(|p| match p {
                            refs::Piece::Area(a) if a.to.is_some() && a.from.row == *r => {
                                from.is_some_and(|x| x < a.from.col)
                                    || to.is_some_and(|x| x > a.last().col)
                            }
                            _ => false,
                        });
                        if short
                            || !x
                                .all
                                .iter()
                                .any(|p| free(p) == free(&refs::pattern(own, *r, *c)))
                        {
                            let say = format!("the formula ={own} of this line does not take in all days, as ={} did.", x.sample);
                            out.add(Kind::Formula, s, Some((*r, *c)), say);
                        }
                    }
                    Some(own) if !own.is_empty() => {
                        let p = refs::pattern(own, *r, *c);
                        let known = x.all.contains(&p)
                            || f.is_some_and(|f| by_field.get(f).is_some_and(|v| v.contains(&p)));
                        if !known {
                            let say = format!("the formula ={own} of the new line{head} is not like those above it, such as ={}.", x.sample);
                            out.add(Kind::Formula, s, Some((*r, *c)), say);
                        }
                    }
                    _ if given || !cell.v.blank() => {}
                    _ if face.fresh
                        && b.plan.across.is_some()
                        && f.is_none()
                        && !loose.contains(c)
                        && !face.used.contains(&(*r, *c)) => {}
                    // a name that went on to the next sheet has what it had
                    _ if matches!(w, Who::Old(n) if was.get(n).is_some_and(|r| before.at(*r, *old).f.is_none())) =>
                        {}
                    _ => {
                        let have = x.last.iter().filter(|x| **x).count();
                        if !x.last.is_empty() && have * 10 >= x.last.len() * 9 {
                            let say = format!("the new line has no formula{head}; the lines above have one, such as ={}.", x.sample);
                            out.add(Kind::Formula, s, Some((*r, *c)), say);
                        }
                    }
                }
            }
        }
    }
}
