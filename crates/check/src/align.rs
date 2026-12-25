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
    /// The columns that moved, when what stands beside them stayed where it was.
    span: Option<(u32, u32)>,
    /// The last row of the old sheet, and how far what follows moved.
    end: u32,
    down: u32,
    /// Typed cells of the old sheet that say something else now: totals and counts, looked at later.
    pub soft: Vec<(u32, u32)>,
}
impl Shift {
    /// Is this a column of the list, and not of what stands beside it and did not move?
    pub fn mine(&self, c: u32) -> bool {
        self.span.is_none_or(|(a, z)| (a..=z).contains(&c))
    }
    pub fn at(&self, r: u32, c: u32) -> (u32, u32) {
        (if self.mine(c) { self.row(r) } else { r }, self.col(c))
    }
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
/// `@+@+@` as `@+@`: a sum of parts, however many there are.
fn series(w: &str) -> String {
    let mut w = w.to_string();
    for (a, b) in [("@+@+", "@+"), ("@,@,", "@,")] {
        while w.contains(a) {
            w = w.replace(a, b);
        }
    }
    w
}
fn parts(f: &str) -> usize {
    let p = refs::pieces(f);
    p.iter().filter(|p| matches!(p, Piece::Area(_))).count()
}
fn kept(old: &Cell, new: &Cell, soft: bool) -> bool {
    if old.empty() {
        return true;
    }
    match (&old.f, &new.f) {
        (Some(a), Some(b)) => {
            a == b
                || words_of(a) == words_of(b)
                || parts(b) > parts(a) && series(&words_of(a)) == series(&words_of(b))
        }
        (None, None) => {
            old.v == new.v
                || soft
                    && match (&old.v, &new.v) {
                        (V::Num(_), V::Num(_)) => true,
                        (V::Text(a), V::Text(b)) => skeleton(a) == skeleton(b),
                        _ => false,
                    }
        }
        // a typed total may become a sum of its lines
        (None, Some(f)) => {
            soft && matches!(old.v, V::Num(_)) && f.to_uppercase().starts_with("SUM(")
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
    let fits_in = |o: u32, n: u32, soft: bool, own: &dyn Fn(&u32) -> bool| {
        old.rows.get(&o).is_none_or(|cells| {
            cells
                .iter()
                .filter(|x| own(x.0))
                .all(|(c, x)| kept(x, new.at(n, cols[c]), soft && !lines(o)))
        })
    };
    let row_fits = |o: u32, n: u32, soft: bool| fits_in(o, n, soft, &|_| true);
    let beside = side.map(|s| s.span).filter(|s| s.0 > 1 || s.1 < width);
    for (soft, span) in [(false, None), (true, None), (false, beside), (true, beside)] {
        // the last rows of the part that moves
        let last = |g: &Grid| match span {
            None => g.end(),
            Some((a, z)) => {
                let full =
                    |x: &(&u32, &BTreeMap<u32, Cell>)| x.1.range(a..=z).any(|c| !c.1.empty());
                g.rows.iter().rev().find(full).map_or(0, |x| *x.0)
            }
        };
        let (n, m) = (last(old), last(new).max(1));
        let ways = match span {
            None => place_rows(n, m, |o, r| row_fits(o, r, soft)),
            Some((a, z)) => {
                let own = |c: &u32| (a..=z).contains(c);
                let stays = (1..=old.end()).all(|r| fits_in(r, r, soft, &|c| !own(c)));
                match stays {
                    true => place_rows(n, m, |o, r| fits_in(o, r, soft, &own)),
                    false => vec![],
                }
            }
        };
        let shift = |rows: BTreeMap<u32, u32>| Shift {
            down: rows.get(&n).map_or(0, |x| x - n),
            rows,
            cols: cols.clone(),
            span,
            end: n,
            soft: vec![],
        };
        // rows that look alike, such as totals: right is where the formulas still point at their own lines
        let one = ways.len() == 1;
        let best = ways.into_iter().map(shift).min_by_key(|s| match one {
            true => (0, 0),
            false => (astray(old, new, s), fuller(old, new, s)),
        });
        if let Some(mut s) = best {
            for (r, cells) in &old.rows {
                for (c, x) in cells {
                    let at = s.at(*r, *c);
                    if x.typed() && new.at(at.0, at.1).v != x.v {
                        s.soft.push((*r, *c));
                    }
                }
            }
            return Ok(s);
        }
    }
    let (n, m) = (old.end(), new.end().max(1));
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
/// The ways the old rows can stand in the new sheet, the simplest first. New rows usually went in at one place: what is
/// above stands where it stood, what is below moved as one.
fn place_rows(n: u32, m: u32, fits: impl Fn(u32, u32) -> bool) -> Vec<BTreeMap<u32, u32>> {
    let mut out = vec![];
    let top = (1..=n).take_while(|r| fits(*r, *r)).count() as u32;
    if top == n {
        out.push((1..=n).map(|r| (r, r)).collect());
    }
    if m > n {
        let d = m - n;
        let low = (1..=n).rev().take_while(|r| fits(*r, *r + d)).count() as u32;
        if low > 0 && top + low >= n {
            for k in (n - low..=top.min(n - 1)).take(60) {
                out.push(
                    (1..=n)
                        .map(|r| (r, if r > k { r + d } else { r }))
                        .collect(),
                );
            }
        }
    }
    if out.is_empty() {
        // several places: from the top down, and from the bottom up
        let mut down: BTreeMap<u32, u32> = (1..=top).map(|r| (r, r)).collect();
        let mut at = top + 1;
        for r in top + 1..=n {
            let Some(x) = (at..=m).find(|x| fits(r, *x)) else {
                return out;
            };
            down.insert(r, x);
            at = x + 1;
        }
        let mut up = BTreeMap::new();
        let mut at = m;
        for r in (1..=n).rev() {
            let Some(x) = (1..=at).rev().find(|x| fits(r, *x)) else {
                break;
            };
            up.insert(r, x);
            at = x - 1;
        }
        out.push(down);
        if up.len() == n as usize {
            out.push(up);
        }
    }
    out
}
/// How many values stand in the old rows that did not stand there: a new line took the place of a total.
fn fuller(old: &Grid, new: &Grid, s: &Shift) -> usize {
    let count = |g: &Grid, r: u32| {
        let row = g.rows.get(&r).into_iter().flatten();
        row.filter(|(c, x)| s.mine(**c) && x.typed()).count()
    };
    let more = |r: &u32| count(new, s.row(*r)).saturating_sub(count(old, *r));
    old.rows.keys().map(more).sum()
}
/// How many formulas of this sheet no longer point at their own cells of it.
fn astray(old: &Grid, new: &Grid, s: &Shift) -> usize {
    let all = old
        .rows
        .iter()
        .flat_map(|(r, x)| x.iter().map(move |c| (*r, c)));
    all.filter(|(r, (c, x))| {
        let Some(f) = x.f.as_ref().filter(|f| !f.is_empty()) else {
            return false;
        };
        let at = s.at(*r, **c);
        let now = new.at(at.0, at.1).f.clone().unwrap_or_default();
        !still(f, &now, s, new, |a, z| {
            a.sheet.is_some() || follows(a, z, s, new)
        })
    })
    .count()
}
/// The same formula: every part of the old one is there and `same`, and what was added to a sum stands on new rows.
fn still(old: &str, now: &str, s: &Shift, g: &Grid, same: impl Fn(&Area, &Area) -> bool) -> bool {
    let (a, z) = (refs::pieces(old), refs::pieces(now));
    if a.len() == z.len() {
        return a.iter().zip(&z).all(|(a, z)| match (a, z) {
            (Piece::Word(a), Piece::Word(z)) => a == z,
            (Piece::Area(a), Piece::Area(z)) => same(a, z),
            _ => false,
        });
    }
    let areas = |p: &[Piece]| -> Vec<Area> {
        let one = |p: &Piece| match p {
            Piece::Area(a) => Some(a.clone()),
            _ => None,
        };
        p.iter().filter_map(one).collect()
    };
    let added: std::collections::HashSet<u32> = s.inserted(g).into_iter().collect();
    let mut left = areas(&a).into_iter().peekable();
    let more = areas(&z).into_iter().all(|z| {
        if left.peek().is_some_and(|a| same(a, &z)) {
            left.next();
            return true;
        }
        z.sheet.is_none() && added.contains(&z.from.row)
    });
    more && left.peek().is_none()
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
                let (nr, nc) = own.at(*r, *c);
                let now = new.at(nr, nc).f.clone().unwrap_or_default();
                let fine = still(f, &now, own, new, |a, z| {
                    let to = a.sheet.as_deref().unwrap_or(&old.name);
                    a.sheet == z.sheet
                        && match (b.shifts.get(to), b.after.sheet(to)) {
                            (Some(s), Some(g)) => follows(a, z, s, g),
                            _ => a == z,
                        }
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
        row: if p.row > 0 { s.at(p.row, p.col).0 } else { 0 },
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
    let row = |r: u32| if r == 0 { 0 } else { s.at(r, old.from.col).0 };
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
