//! The lines that were meant: each under its headings, on its sheet, in its block, once, and to be seen.
use crate::read::{Cell, Grid, V};
use crate::refs;
use crate::same::{ditto, mark, month_word, same, says, says_for, show, show_cell, words};
use crate::{name, Both, Faults, Kind, Who};
use chrono::Datelike;
use model::{Layout, Record, Region, Value};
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
    /// The field whose values stand over the columns of this sheet.
    pub over: Option<usize>,
    /// First and last column of the list.
    pub span: (u32, u32),
}
#[derive(Clone, Debug)]
struct Across {
    row: u32,
    off: BTreeMap<usize, u32>,
    /// Which of the columns with the same heading: every measure may have all the days for itself.
    nth: BTreeMap<usize, usize>,
    by_day: bool,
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
    pub habits: Habits,
}
/// How people fill a cell that says no value of its own.
#[derive(Clone, Debug, Default)]
pub struct Habits {
    /// Fields that number the lines.
    pub serial: HashSet<usize>,
    /// Fields written once and left empty while they stay the same.
    once: HashSet<usize>,
    /// Words of this office for “the same as above”.
    marks: HashSet<String>,
    /// Dates written as the day of the month only.
    days: HashSet<usize>,
    late: bool,
}
impl Habits {
    fn learn(&mut self, region: &Region, g: &Grid, side: &Side) {
        for (f, c) in &side.cols {
            let (mut last, mut before): (Option<f64>, Option<&Value>) = (None, None);
            let (mut on, mut all) = (0, 0);
            for (r, n) in &side.lines {
                let (cell, v) = (g.at(*r, *c), &region.rows[*n].cells[*f].value);
                if let (Some(n), None) = (cell.v.num(), &cell.f) {
                    if let Some(l) = last {
                        all += 1;
                        on += (n == l + 1.0 || n == 1.0 && l > 1.0) as usize;
                    }
                    last = Some(n);
                }
                let day = v.as_date().map(|d| d.day() as f64);
                if day.is_some() && cell.v.num() == day {
                    self.days.insert(*f);
                }
                if before == Some(v) && !v.is_blank() && cell.f.is_none() {
                    if cell.v.blank() {
                        self.once.insert(*f);
                    } else if let Some(t) = mark(&cell.v).filter(|t| {
                        !same(v, &cell.v) && t.len() < 20 && !t.chars().any(|c| c.is_numeric())
                    }) {
                        self.marks.insert(t);
                    }
                }
                before = Some(v);
            }
            if all > 2 && on * 10 >= all * 9 {
                self.serial.insert(*f);
            }
        }
    }
    fn again(&self, v: &V) -> bool {
        ditto(v) || mark(v).is_some_and(|t| self.marks.contains(&t))
    }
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
            let Some(v) = groups.get(sheet) else { continue };
            // the same list may be plain lines on one sheet and have days or names across on another
            let mut on: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
            for (m, c, _) in v {
                on.entry(*m).or_default().push(*c);
            }
            let away = |i: &usize| {
                let said = |n: &usize| !region.rows[*n].cells[*i].value.is_blank();
                !side.cols.contains_key(i) && side.lines.values().any(said)
            };
            let one: BTreeMap<usize, (u32, f64)> = on
                .into_iter()
                .filter_map(|(m, c)| Some((m, most(c)?)))
                .collect();
            side.over = p.across.iter().chain(&p.base).copied().find(away);
            if side.over.is_none() && one.values().all(|x| x.1 > 0.9) {
                side.cols.extend(one.into_iter().map(|(m, x)| (m, x.0)));
            }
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
            if let (Some(a), Some(v)) = (side.over, groups.get(sheet)) {
                let learn = |by_day| Across::learn(region, g, side.first, a, v, by_day);
                side.across = learn(false).or_else(|| learn(true));
            }
            let wide = groups.get(sheet).into_iter().flatten().map(|x| x.1);
            let all: BTreeSet<u32> = side.cols.values().copied().chain(wide).collect();
            let top = most(side.heads.values().copied()).map_or(0, |x| x.0);
            let mut span = (
                all.first().copied().unwrap_or(1),
                all.last().copied().unwrap_or(1),
            );
            while span.0 > 1 && top > 0 && !g.at(top, span.0 - 1).empty() {
                span.0 -= 1;
            }
            while top > 0 && !g.at(top, span.1 + 1).empty() {
                span.1 += 1;
            }
            side.span = span;
        }
        for (sheet, side) in &p.sheets {
            if let Some(g) = before.sheet(sheet) {
                p.habits.learn(region, g, side);
            }
        }
        p.habits.late = before.late;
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
        by_day: bool,
    ) -> Option<Self> {
        // a few hundred are enough to know the pattern
        let step = (v.len() / 1500).max(1);
        let mut votes = vec![];
        let sample: Vec<_> = v.iter().filter(|x| x.2 % step == 0).collect();
        for (m, c, n) in &sample {
            let day = &region.rows[*n].cells[a].value;
            let from = c.saturating_sub(40).max(1);
            let head = &region.fields[*m].heading;
            let near = (from..=*c).rev().find_map(|x| {
                (1..first)
                    .rev()
                    .find(|r| says_for(g.at(*r, x), day, head, by_day))
                    .map(|r| (r, x))
            });
            if let Some((r, x)) = near {
                let same = |y: &u32| says_for(g.at(r, *y), day, head, by_day);
                let nth = (1..x).filter(same).count();
                votes.push((r, *m, (c - x, nth)));
            }
        }
        let row = most(votes.iter().map(|x| x.0))?.0;
        votes.retain(|x| x.0 == row);
        if (votes.len() as f64) < 0.8 * sample.len() as f64 {
            return None;
        }
        let ms: BTreeSet<usize> = v.iter().map(|x| x.0).collect();
        let (mut off, mut nth) = (BTreeMap::new(), BTreeMap::new());
        for m in &ms {
            let own = most(votes.iter().filter(|x| x.1 == *m).map(|x| x.2))?.0;
            off.insert(*m, own.0);
            nth.insert(*m, own.1);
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
            nth,
            by_day,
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
    numbered(b, out);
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
        let was = b.before.sheet(&g.name);
        if was.is_some() && (b.plan.sheets.contains_key(&g.name) || !began(b, was, g)) {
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
        let mut cols = side.cols.clone();
        for (f, r) in &side.heads {
            let want = old.at(*r, side.cols[f]);
            // what stands behind the days moves with their number
            let c = cols.get_mut(f).expect("it has a heading");
            if side.over.is_some() && said(want) != said(g.at(*r, *c)) {
                let row = g.rows.get(r).into_iter().flatten();
                let hit = row.rev().find(|(_, x)| said(x) == said(want));
                *c = hit.map_or(*c, |x| *x.0);
            }
            let c = *c;
            let have = g.at(*r, c);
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
        let lines = if side.over.is_some() {
            standing(b, side, old, g, &cols)
        } else {
            BTreeMap::new()
        };
        b.faces.insert(
            g.name.clone(),
            Face {
                fresh: true,
                cols,
                lines,
                like: like.clone(),
                first: side.first,
                ..Face::default()
            },
        );
    }
}
/// A sheet that waited for its first lines, under the same headings as the others, has some now.
fn began(b: &Both, was: Option<&Grid>, g: &Grid) -> bool {
    let typed = |g: &Grid| {
        let all = g.rows.values().flat_map(|r| r.values());
        all.filter(|c| c.typed()).count()
    };
    let more = was.is_some_and(|w| typed(w) < typed(g));
    let like = |side: &Side, old: &Grid| {
        let same =
            |(f, r): (&usize, &u32)| said(old.at(*r, side.cols[f])) == said(g.at(*r, side.cols[f]));
        side.heads.len() > 1 && side.heads.iter().all(same)
    };
    let mut sides = b.plan.sheets.iter();
    more && sides.any(|(s, side)| b.before.sheet(s).is_some_and(|o| like(side, o)))
}
/// The names down the side of a sheet with days across go on to the next one, each once, whether they have values or not.
fn standing(
    b: &Both,
    side: &Side,
    old: &Grid,
    new: &Grid,
    cols: &BTreeMap<usize, u32>,
) -> BTreeMap<u32, Who> {
    let texts = |g: &Grid, cols: &BTreeMap<usize, u32>, r: u32| -> Vec<String> {
        let c = b.plan.base.iter().filter_map(|f| cols.get(f));
        c.map(|c| said(g.at(r, *c))).collect()
    };
    let mut left: Vec<(usize, Vec<String>)> = side
        .lines
        .iter()
        .map(|(r, n)| (*n, texts(old, &side.cols, *r)))
        .collect();
    let mut out = BTreeMap::new();
    for r in new.rows.range(side.first.min(new.end())..).map(|x| *x.0) {
        let own = texts(new, cols, r);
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
    /// The fields that have one column on a sheet like this one.
    fn fields(&self, side: &Side) -> Vec<usize> {
        let (p, plain) = (&self.plan, side.over.is_none());
        let own = p.measures.iter().filter(|_| plain);
        p.base.iter().chain(own).copied().collect()
    }
    /// The old sheet had values of this field without a column for them: a title or a block said them.
    fn elsewhere(&self, sheet: &str, f: usize) -> bool {
        let side = self.side(&self.faces[sheet]);
        let said = |n: &usize| !self.region.rows[*n].cells[f].value.is_blank();
        !side.cols.contains_key(&f) && side.lines.values().any(said)
    }
    /// The field over the columns, if any sheet has one there.
    fn across(&self) -> Option<usize> {
        let mut own = self.plan.order.iter();
        self.plan
            .across
            .or_else(|| own.find_map(|s| self.plan.sheets[s].over))
    }
    pub fn side(&self, face: &Face) -> &Side {
        &self.plan.sheets[&face.like]
    }
    /// Is there a column headed with this very day or name?
    fn exact(&self, sheet: &str, day: &Value) -> bool {
        let one = self.side(&self.faces[sheet]).across.as_ref();
        let at = one.and_then(|a| self.group(sheet, day, *a.off.keys().next()?));
        at.is_some_and(|(r, c)| same(day, &self.grid(sheet).at(r, c).v))
    }
    /// The column of a measure for the day or name of a record.
    fn group(&self, sheet: &str, day: &Value, m: usize) -> Option<(u32, u32)> {
        let face = &self.faces[sheet];
        let a = self.side(face).across.as_ref()?;
        let row = if face.fresh {
            a.row
        } else {
            self.shifts[sheet].row(a.row)
        };
        let cells = self.grid(sheet).rows.get(&row)?;
        let head = &self.region.fields[m].heading;
        let hit = |exact: bool| {
            cells
                .iter()
                .filter(|(_, c)| {
                    if exact {
                        same(day, &c.v)
                    } else {
                        says_for(c, day, head, a.by_day)
                    }
                })
                .nth(a.nth[&m])
                .map(|(c, _)| (row, *c))
        };
        hit(true).or_else(|| hit(false))
    }
}
/// Does the cell hold what was meant?
fn holds(h: &Habits, g: &Grid, face: &Face, row: u32, at: (usize, u32), want: &Value) -> bool {
    let (f, col) = at;
    let c = g.at(row, col);
    if want.is_blank() {
        // the workbook's own number of the line is looked at later
        return c.f.is_some() || c.v.blank() || h.serial.contains(&f) && c.v.num().is_some();
    }
    if same(want, &c.v) {
        return true;
    }
    if h.days.contains(&f) && want.as_date().map(|d| d.day() as f64) == c.v.num() {
        return true;
    }
    if h.late && want.as_date().is_some() {
        if let Some(n) = c.v.num() {
            return same(want, &V::Num(n + 1462.0));
        }
    }
    let left = |c: &Cell| h.again(&c.v) || h.once.contains(&f) && c.empty();
    if !left(c) {
        return false;
    }
    let above = face.lines.range(..row).rev().map(|(r, _)| g.at(*r, col));
    let mut above = above.skip_while(|c| left(c));
    above.next().is_some_and(|c| same(want, &c.v))
}
/// The numbers the workbook gave to the new lines go on from the line above, or begin again.
fn numbered(b: &Both, out: &mut Faults) {
    for (s, face) in &b.faces {
        let g = b.grid(s);
        for (r, n) in &face.given {
            for f in &b.plan.habits.serial {
                let Some(c) = face.cols.get(f) else { continue };
                let x = g.at(*r, *c);
                let blank = b.new[*n].cells[*f].value.is_blank();
                let (true, None, Some(have)) = (blank, &x.f, x.v.num()) else {
                    continue;
                };
                let mut above = face.lines.range(..*r).rev();
                let Some(last) = above.find_map(|(r, _)| g.at(*r, *c).v.num()) else {
                    continue;
                };
                if have != last + 1.0 && have != 1.0 {
                    let head = &b.region.fields[*f].heading;
                    let say = format!(
                        "“{head}” of this new line should be {}, found {}.",
                        crate::same::plain(last + 1.0),
                        show_cell(x)
                    );
                    out.add(Kind::Value, s, Some((*r, *c)), say);
                }
            }
        }
    }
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
    let mut last: Option<(String, u32)> = None;
    let new = b.new;
    for (n, rec) in new.iter().enumerate() {
        let val = |f: usize| rec.cells.get(f).map_or(&Value::Null, |c| &c.value);
        if rec.cells.iter().all(|c| c.value.is_blank()) {
            continue;
        }
        let homes: Vec<&String> = home(b, n, &sheets);
        let h = &b.plan.habits;
        let blank = |s: &str, f: usize| val(f).is_blank() || b.elsewhere(s, f);
        let misses = |s: &str, r: u32| -> Vec<usize> {
            let (face, g) = (&b.faces[s], b.grid(s));
            let miss = |f: &&usize| {
                !face
                    .cols
                    .get(f)
                    .map_or(blank(s, **f), |c| holds(h, g, face, r, (**f, *c), val(**f)))
            };
            let all = b.fields(b.side(face));
            all.iter().filter(miss).copied().collect()
        };
        let fits = |s: &str, r: u32| misses(s, r).is_empty();
        let over = |s: &str| b.side(&b.faces[s]).over;
        let (wide, plain): (Vec<&String>, Vec<&String>) =
            homes.iter().partition(|s| over(s).is_some());
        // The line under the last one first: that is where it nearly always is.
        let mut found: Option<(String, u32)> = None;
        if !plain.is_empty() {
            if let Some((s, r)) = last.as_ref().filter(|x| plain.contains(&&x.0)) {
                let next = free[s].range(r + 1..).take(6).find(|r| fits(s, **r));
                found = next.map(|r| (s.clone(), *r));
            }
            for s in &plain {
                found = found.or_else(|| {
                    free[*s]
                        .iter()
                        .find(|r| fits(s, **r))
                        .map(|r| ((*s).clone(), *r))
                });
            }
            // A line people had begun and that is whole now.
            for s in &plain {
                let begun = |o: usize| {
                    let was = &b.region.rows[o].cells;
                    was.iter()
                        .zip(&rec.cells)
                        .any(|(a, z)| a.value.is_blank() && !z.value.is_blank())
                };
                let old = |x: &(&u32, &Who)| match x.1 {
                    Who::Old(o) => begun(*o) && fits(s, *x.0),
                    Who::New(_) => false,
                };
                found = found.or_else(|| {
                    b.faces[*s]
                        .lines
                        .iter()
                        .find(old)
                        .map(|x| ((*s).clone(), *x.0))
                });
            }
        }
        if found.is_none() {
            let known = b.plan.base.iter().filter(|f| !val(**f).is_blank()).count();
            let mut near = None;
            for s in &wide {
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
                if let Some((w, m, r)) = best.filter(|x| 2 * x.0 < known.max(1)) {
                    if near.is_none_or(|x| (w, m) < x) {
                        near = Some((w, m));
                        found = Some(((*s).clone(), r));
                    }
                }
            }
        }
        let Some((s, r)) = found else {
            missing(b, n, &homes, &free, out);
            continue;
        };
        if let Some(a) = over(&s) {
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
    let face = &b.faces[sheet];
    let Some(a) = b.side(face).over else { return 0 };
    let Some(x) = b.side(face).across.as_ref() else {
        return 0;
    };
    let miss = |(m, off): &(&usize, &u32)| {
        let Some((_, start)) = b.group(sheet, &b.new[n].cells[a].value, **m) else {
            return true;
        };
        !holds(
            &b.plan.habits,
            b.grid(sheet),
            face,
            row,
            (**m, start + **off),
            &b.new[n].cells[**m].value,
        )
    };
    x.off.iter().filter(miss).count()
}
fn measures(b: &mut Both, s: &str, r: u32, n: usize, day: &Value, out: &mut Faults) {
    let face = &b.faces[s];
    let Some(x) = b.side(face).across.clone() else {
        out.unsure("the new values under the days or names, because it could not be read where those stand over the columns".into());
        return;
    };
    let g = b.grid(s);
    let mut used = vec![];
    for (m, off) in &x.off {
        let want = &b.new[n].cells[*m].value;
        let Some((top, start)) = b.group(s, day, *m) else {
            if !want.is_blank() {
                let say = format!("no column is headed {}; its values are missing.", show(day));
                out.add(Kind::Value, s, None, say);
            }
            continue;
        };
        used.push((top, start));
        let c = start + off;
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
        if !holds(&b.plan.habits, g, face, r, (*m, c), want) {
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
    // headings such as 1, 2, 3 say no month, the name of the sheet does
    if let Some(d) = b.across().and_then(|a| b.new[n].cells[a].value.as_date()) {
        let of = |r: &Record| b.across().and_then(|a| r.cells[a].value.as_date());
        // unless a sheet runs from the 26th to the 25th
        let split = b.plan.sheets.iter().any(|(s, side)| {
            let all = b.region.rows.iter().filter_map(|r| {
                let own = r.cells.iter().find_map(|c| at(&c.at))?.0;
                of(r).filter(|_| own == s && side.over.is_some())
            });
            let months: BTreeSet<u32> = all.map(|d| d.month()).collect();
            months.len() > 1
        });
        let told = |s: &&String| !split && tells(s, d).0;
        let hit: Vec<&String> = sheets.iter().filter(told).collect();
        if !hit.is_empty() {
            return hit;
        }
    }
    if let Some(a) = b.across() {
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
    let a = b.across().filter(|_| b.plan.sheets.len() > 1)?;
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
    let h = &b.plan.habits;
    let mut best: Option<(usize, &String, u32)> = None;
    for s in homes {
        let (face, g) = (&b.faces[*s], b.grid(s));
        for r in &free[*s] {
            let ok = |f: &&usize| {
                face.cols
                    .get(f)
                    .is_some_and(|c| holds(h, g, face, *r, (**f, *c), &rec.cells[**f].value))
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
            for f in &b.fields(b.side(face)) {
                let want = &rec.cells[*f].value;
                let head = &b.region.fields[*f].heading;
                let Some(c) = face.cols.get(f) else {
                    if !want.is_blank() && !b.elsewhere(s, *f) {
                        out.add(Kind::Value, s, None, format!("there is no column “{head}”, so {} of the line {who} has no place.", show(want)));
                    }
                    continue;
                };
                if !holds(h, g, face, r, (*f, *c), want) {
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
                    // where the days stand could not be read, and that is said elsewhere
                    let known = side.over.is_none() || side.across.is_some();
                    let mine = known && b.shifts.get(s).is_none_or(|x| x.mine(*c));
                    if mine && was.is_none_or(Cell::empty) && side.lines.contains_key(o) {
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
/// Does the name of a sheet tell the month of a day, and its year?
fn tells(name: &str, d: chrono::NaiveDate) -> (bool, bool) {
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
        out.unsure(format!(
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
    let mut out = out.replace('_', "");
    // the number of days is another one every month: a sum of single cells has another length
    for sep in ['+', ','] {
        let cell = out.split(sep).nth(1).unwrap_or("").to_string();
        let (two, one) = (format!("{sep}{cell}{sep}{cell}"), format!("{sep}{cell}"));
        while cell.contains('C') && out.contains(&two) {
            out = out.replace(&two, &one);
        }
    }
    out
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
            // another list beside this one
            if c < side.span.0 || c > side.span.1 && side.over.is_none() {
                continue;
            }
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
        let over = b.side(face).over.is_some();
        let (back, loose) = if face.fresh && over {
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
                        let (from, to) = (days.clone().min(), days.clone().max());
                        let single: BTreeSet<u32> = refs::pieces(own)
                            .iter()
                            .filter_map(|p| match p {
                                refs::Piece::Area(a) if a.to.is_none() && a.from.row == *r => {
                                    Some(a.from.col)
                                }
                                _ => None,
                            })
                            .collect();
                        let step = single
                            .iter()
                            .zip(single.iter().skip(1))
                            .map(|(a, z)| z - a)
                            .min();
                        // =C4+E4+G4: a day of the same kind is not among them
                        let gone = step.filter(|_| single.len() > 2).is_some_and(|s| {
                            let of = |c: u32| c.abs_diff(*single.first().unwrap_or(&c)) % s == 0;
                            days.clone().any(|c| of(c) && !single.contains(&c))
                        });
                        let short = gone
                            || refs::pieces(own).iter().any(|p| match p {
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
                        // one formula in an old line or two says nothing of the others
                        let have = x.last.iter().filter(|x| **x).count();
                        if !known && 2 * have >= x.last.len() {
                            let say = format!("the formula ={own} of the new line{head} is not like those above it, such as ={}.", x.sample);
                            out.add(Kind::Formula, s, Some((*r, *c)), say);
                        }
                    }
                    _ if given || !cell.v.blank() => {}
                    _ if face.fresh
                        && over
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
