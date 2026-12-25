//! Where every row and column of the old sheet stands in the new one, and whether all of it is still there.
use crate::lines::Side;
use crate::read::{Cell, Grid, V};
use crate::refs::{self, Area, Piece, Point};
use crate::same::show_cell;
use crate::{name, Both, Fault, Faults, Kind};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default)]
pub struct Shift {
    pub rows: BTreeMap<u32, u32>,
    pub cols: BTreeMap<u32, u32>,
    /// The last row of the old sheet, and how far what follows moved.
    end: u32,
    down: u32,
    /// Typed cells of the old sheet that say something else now: totals and counts, looked at later.
    pub soft: Vec<(u32, u32)>,
}
impl Shift {
    pub fn row(&self, r: u32) -> u32 {
        match self.rows.get(&r) {
            Some(n) => *n,
            None if r > self.end => r + self.down,
            // an empty row between: it goes with the next one
            None => self
                .rows
                .range(r..)
                .next()
                .map_or(r, |(o, n)| n - (o - r).min(*n - 1)),
        }
    }
    pub fn col(&self, c: u32) -> u32 {
        self.cols.get(&c).copied().unwrap_or_else(|| {
            let last = self.cols.iter().next_back().map_or(0, |(o, n)| n - o);
            c + last
        })
    }
    /// Rows of the new sheet that were not there before.
    pub fn inserted(&self, new: &Grid) -> Vec<u32> {
        let old: std::collections::HashSet<u32> = self.rows.values().copied().collect();
        new.rows
            .keys()
            .copied()
            .filter(|r| !old.contains(r))
            .collect()
    }
}
/// The words of a text without its numbers.
pub fn skeleton(t: &str) -> String {
    let mut s = String::new();
    for w in crate::same::words(t) {
        s.push_str(if w.starts_with(|c: char| c.is_ascii_digit()) {
            "#"
        } else {
            &w
        });
        s.push(' ');
    }
    s
}
fn words_of(f: &str) -> String {
    refs::pieces(f)
        .into_iter()
        .map(|p| match p {
            Piece::Word(w) => w,
            Piece::Area(_) => "@".into(),
        })
        .collect()
}
fn kept(old: &Cell, new: &Cell, soft: bool) -> bool {
    if old.empty() {
        return true;
    }
    match (&old.f, &new.f) {
        (Some(a), Some(b)) => a == b || words_of(a) == words_of(b),
        (None, None) => {
            old.v == new.v
                || soft
                    && match (&old.v, &new.v) {
                        (V::Num(_), V::Num(_)) => true,
                        (V::Text(a), V::Text(b)) => skeleton(a) == skeleton(b),
                        _ => false,
                    }
        }
        _ => false,
    }
}
pub fn align(old: &Grid, new: &Grid, side: Option<&Side>) -> Result<Shift, Box<Fault>> {
    let width = old
        .rows
        .values()
        .filter_map(|r| r.keys().next_back())
        .max()
        .copied()
        .unwrap_or(0);
    let head = side.map_or(0, |s| s.first).max(1);
    let fits = |c: u32, n: u32| {
        old.rows.range(..head).all(|(r, cells)| {
            cells
                .get(&c)
                .is_none_or(|x| x.f.is_some() || kept(x, new.at(*r, n), false))
        })
    };
    let mut cols: BTreeMap<u32, u32> = (1..=width).map(|c| (c, c)).collect();
    if side.is_some() && !(1..=width).all(|c| fits(c, c)) {
        let mut at = 1;
        let mut found = BTreeMap::new();
        for c in 1..=width {
            // days put in between move the columns after them
            match (at..=at + 200).find(|n| fits(c, *n)) {
                Some(n) => {
                    found.insert(c, n);
                    at = n + 1;
                }
                None => break,
            }
        }
        if found.len() == width as usize {
            cols = found;
        }
    }
    let lines = |r: u32| side.is_some_and(|s| s.lines.contains_key(&r));
    let row_fits = |o: u32, n: u32, soft: bool| {
        old.rows.get(&o).is_none_or(|cells| {
            cells
                .iter()
                .all(|(c, x)| kept(x, new.at(n, cols[c]), soft && !lines(o)))
        })
    };
    let (n, m) = (old.end(), new.end().max(1));
    for soft in [false, true] {
        if let Some(rows) = place_rows(n, m, |o, r| row_fits(o, r, soft)) {
            let mut s = Shift {
                down: if n == 0 {
                    0
                } else {
                    rows.get(&n).map_or(0, |x| x - n)
                },
                rows,
                cols: cols.clone(),
                end: n,
                soft: vec![],
            };
            for (r, cells) in &old.rows {
                for (c, x) in cells {
                    if x.typed() && new.at(s.rows[r], cols[c]).v != x.v {
                        s.soft.push((*r, *c));
                    }
                }
            }
            return Ok(s);
        }
    }
    // Say which cell is the first that has no place.
    let same_place = (1..=n).take_while(|r| row_fits(*r, *r, true)).count() as u32;
    let r = same_place + 1;
    let best = (r..=m)
        .max_by_key(|x| {
            let hit = old.rows.get(&r).map_or(0, |cells| {
                cells
                    .iter()
                    .filter(|(c, v)| kept(v, new.at(*x, cols[c]), false))
                    .count()
            });
            (hit, std::cmp::Reverse(*x))
        })
        .unwrap_or(r);
    let (c, x) = old
        .rows
        .get(&r)
        .and_then(|cells| {
            cells
                .iter()
                .find(|(c, v)| !kept(v, new.at(best, cols[c]), !lines(r)))
        })
        .map_or((1, Cell::default()), |(c, x)| (*c, x.clone()));
    let was = match &x.f {
        Some(f) => format!("the formula ={f}"),
        None => show_cell(&x),
    };
    Err(Box::new(Fault {
        kind: Kind::Changed,
        sheet: old.name.clone(),
        cell: name(best, cols.get(&c).copied().unwrap_or(c)),
        say: format!(
            "{was} stood here before (cell {}) and must stay; now there is {}.",
            name(r, c),
            show_cell(new.at(best, cols.get(&c).copied().unwrap_or(c)))
        ),
    }))
}
/// New rows usually went in at one place: what is above stands where it stood, what is below moved as one.
fn place_rows(n: u32, m: u32, fits: impl Fn(u32, u32) -> bool) -> Option<BTreeMap<u32, u32>> {
    let top = (1..=n).take_while(|r| fits(*r, *r)).count() as u32;
    if top == n {
        return Some((1..=n).map(|r| (r, r)).collect());
    }
    if m >= n {
        let d = m - n;
        let low = (1..=n).rev().take_while(|r| fits(*r, *r + d)).count() as u32;
        if low > 0 && top + low >= n {
            let k = n - low;
            return Some(
                (1..=n)
                    .map(|r| (r, if r > k { r + d } else { r }))
                    .collect(),
            );
        }
    }
    // several places
    let mut out: BTreeMap<u32, u32> = (1..=top).map(|r| (r, r)).collect();
    let mut at = top + 1;
    for r in top + 1..=n {
        let x = (at..=m).find(|x| fits(r, *x))?;
        out.insert(r, x);
        at = x + 1;
    }
    Some(out)
}
/// Every old formula still points at the same cells, or at those and the new rows beside them.
pub fn formulas(b: &Both, out: &mut Faults) {
    for old in &b.before.sheets {
        let own = &b.shifts[&old.name];
        let new = b.after.sheet(&old.name).expect("aligned before");
        for (r, cells) in &old.rows {
            for (c, x) in cells {
                let Some(f) = x.f.as_ref().filter(|f| !f.is_empty()) else {
                    continue;
                };
                let (nr, nc) = (own.row(*r), own.col(*c));
                let now = new.at(nr, nc).f.clone().unwrap_or_default();
                let fine =
                    refs::pieces(f)
                        .iter()
                        .zip(refs::pieces(&now).iter())
                        .all(|(a, z)| match (a, z) {
                            (Piece::Word(a), Piece::Word(z)) => a == z,
                            (Piece::Area(a), Piece::Area(z)) => {
                                let to = a.sheet.as_deref().unwrap_or(&old.name);
                                a.sheet == z.sheet
                                    && match (b.shifts.get(to), b.after.sheet(to)) {
                                        (Some(s), Some(g)) => follows(a, z, s, g),
                                        _ => a == z,
                                    }
                            }
                            _ => false,
                        });
                if !fine {
                    let want = expected(f, own);
                    out.add(
                        Kind::Changed,
                        &old.name,
                        Some((nr, nc)),
                        format!("the formula that stood here pointed at other cells: expected ={want}, found ={now}."),
                    );
                }
            }
        }
    }
}
fn expected(f: &str, s: &Shift) -> String {
    let go = |p: Point| Point {
        row: if p.row > 0 { s.row(p.row) } else { 0 },
        col: if p.col > 0 { s.col(p.col) } else { 0 },
        ..p
    };
    refs::pieces(f)
        .into_iter()
        .map(|p| match p {
            Piece::Word(w) => w,
            Piece::Area(a) if a.sheet.is_none() => refs::show(&Area {
                from: go(a.from),
                to: a.to.map(go),
                ..a
            }),
            Piece::Area(a) => refs::show(&a),
        })
        .collect()
}
fn follows(old: &Area, new: &Area, s: &Shift, g: &Grid) -> bool {
    if old.to.is_some() != new.to.is_some() {
        return false;
    }
    let row = |r: u32| if r == 0 { 0 } else { s.row(r) };
    let col = |c: u32| if c == 0 { 0 } else { s.col(c) };
    let (a, z) = (old.from, old.last());
    let (na, nz) = (new.from, new.last());
    if old == new && (z.row > s.end || a.row == 0) {
        return true;
    }
    if old.to.is_none() {
        return (row(a.row), col(a.col)) == (na.row, na.col);
    }
    let added: std::collections::HashSet<u32> = s.inserted(g).into_iter().collect();
    let grew = |from: u32, to: u32| {
        from <= to && (from..to).all(|r| added.contains(&r) || !g.rows.contains_key(&r))
    };
    let rows = grew(na.row, row(a.row)) && {
        let end = row(z.row);
        end <= nz.row && (end + 1..=nz.row).all(|r| added.contains(&r) || !g.rows.contains_key(&r))
    };
    let cols = na.col == col(a.col) && nz.col >= col(z.col);
    rows && cols
}
