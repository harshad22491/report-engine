//! Lists with a total after each month, week or fortnight: a new one gets its own part and total behind the last.
use super::*;
use crate::join::spans::{all, stretches, Span, Stretch};

/// The parts of such a list on one sheet.
pub(super) struct Turns {
    span: Span,
    /// Field of the list that holds the day.
    field: usize,
    pub parts: Vec<Stretch>,
    /// Rows from the last record to the end of the total, and free rows behind it.
    pub k: u32,
    pub gap: u32,
    /// The parts on the other sheets, the newest first.
    sisters: Vec<(usize, Vec<Stretch>)>,
}
/// First and last record of a part.
type Ends = (u32, u32);
fn ends_of(q: &Stretch) -> Ends {
    let b = &q.body;
    (b.first().map_or(0, |l| l.r), b.last().map_or(0, |l| l.r))
}
impl Turns {
    /// The part a record belongs to.
    pub fn start(&self, p: &Place, r: &Record) -> Option<NaiveDate> {
        let i = p.fields.iter().position(|f| *f == Some(self.field))?;
        let day = match &r.cells.get(i)?.value {
            Value::Text(t) => text::full_date(t, false)?.as_date(),
            v => v.as_date(),
        };
        day.map(|d| self.span.start(d))
    }
    /// What the totals so far say in one of their cells, the newest first.
    fn said(&self, book: &Book, sheet: usize, off: u32, c: u32) -> Vec<(NaiveDate, String)> {
        let of = |i: usize, q: &Stretch| {
            let x = book.sheets[i].get(ends_of(q).1 + off, c);
            (q.start, x.map(|x| show(&x.value)).unwrap_or_default())
        };
        let own = self.parts.iter().map(|q| (sheet, q)).rev();
        let more = self.sisters.iter();
        let more = more.flat_map(|(i, v)| v.iter().rev().map(|q| (*i, q)));
        let all = own.chain(more).filter(|(_, q)| q.closed);
        all.map(|(i, q)| of(i, q)).collect()
    }
    /// The last two parts that follow each other, on this sheet or on the newest one that has two.
    fn pair(&self, sheet: usize) -> Option<(usize, &Stretch, &Stretch)> {
        let own = std::iter::once((sheet, &self.parts));
        let mut all = own.chain(self.sisters.iter().map(|(i, v)| (*i, v)));
        all.find_map(|(i, v)| Some((i, v.get(v.len().checked_sub(2)?)?, v.last()?)))
    }
}
/// Whether a formula reaches above a row.
fn above(f: &str, row: u32) -> bool {
    formula::parts(f).iter().any(|p| match p {
        formula::Part::Ref("", a, _) => a.row.is_some_and(|r| r.0 < row),
        _ => false,
    })
}
/// Rows a total takes under the last record of a part, and free rows before the next part.
fn tail(sheet: &Sheet, t: &Table, end: u32, next: u32) -> Option<(u32, u32)> {
    let (c1, c2) = ends(t)?;
    let last = (end + 1..next)
        .rev()
        .find(|r| used(sheet, *r, c1, c2) || t.totals.contains(r))?;
    let has = t.totals.iter().any(|r| *r > end && *r <= last);
    has.then(|| (last - end, next - last - 1))
}
type Model = Option<(u32, u32)>;
fn parts(book: &Book, p: &Place, s: Span, j: usize) -> Option<(Vec<Stretch>, Model)> {
    let sheet = &book.sheets[p.flat.sheet];
    let t = &p.flat.table;
    let mut parts = stretches(p.flat, sheet, s, j)?;
    let at: Vec<Ends> = parts.iter().map(ends_of).collect();
    // as every part but the last shows
    let model = at
        .windows(2)
        .filter_map(|w| tail(sheet, t, w[0].1, w[1].0))
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1)));
    let n = parts.len();
    if let (Some((k, _)), true) = (model, n > 1) {
        // the total of all parts under a last part that has none yet
        let up = |i: usize| {
            (at[i].1 + 1..=at[i].1 + k)
                .filter_map(|r| sheet.index.get(&r))
                .flat_map(|i| &sheet.rows[*i].cells)
                .filter_map(|x| x.formula.as_deref())
                .any(|f| above(f, at[i].0))
        };
        // a total of the last part begins at one of its records
        let own = |r: u32| {
            let cells = sheet.index.get(&r).map(|i| &sheet.rows[*i].cells);
            let mut formulas = cells
                .into_iter()
                .flatten()
                .filter_map(|x| x.formula.as_deref());
            formulas.any(|f| {
                formula::parts(f).iter().any(|p| match p {
                    formula::Part::Ref("", a, _) => a
                        .row
                        .is_some_and(|x| x.0 >= at[n - 1].0 && x.0 <= at[n - 1].1),
                    _ => false,
                })
            })
        };
        let end = at[n - 1].1;
        let has = (end + 1..=end + k).any(|r| t.totals.contains(&r));
        parts[n - 1].closed = has && ((end + 1..=end + k).any(own) || up(n - 2) || !up(n - 1));
    }
    Some((parts, model))
}
/// The parts of list `i`, when its totals or those of its sister sheets follow the calendar.
pub(super) fn turns(book: &Book, places: &[Place], i: usize) -> Option<Turns> {
    let on = |p: &&Place| p.flat.sheet == places[i].flat.sheet;
    if places.iter().filter(on).count() != 1 || places[i].flat.cross.is_some() {
        return None;
    }
    // the list itself, else the newest sheet that shows it
    let own = |j: usize| -> Option<Vec<(Span, usize)>> {
        let fits = all(places[j].flat, &book.sheets[places[j].flat.sheet])?;
        let here = |f: usize| {
            let at = places[j].fields.iter().position(|x| *x == Some(f))?;
            places[i].fields[at]
        };
        let fits = fits.into_iter();
        Some(fits.filter_map(|(s, f)| Some((s, here(f)?))).collect())
    };
    let order = || std::iter::once(i).chain((0..places.len()).rev().filter(|j| *j != i));
    // a sheet with one or two days a week would do as days; the other sheets show more
    let fits: Vec<Option<Vec<_>>> = order().map(own).collect();
    let none = fits.iter().filter(|v| v.is_none()).count();
    let fits: Vec<Vec<(Span, usize)>> = fits.into_iter().flatten().collect();
    let fits: Vec<_> = fits.into_iter().filter(|v| !v.is_empty()).collect();
    if none * 5 > fits.len() {
        return None;
    }
    let first = fits.first()?;
    let says = |x: &(Span, usize)| fits.iter().filter(|v| v.contains(x)).count();
    let most = first.iter().map(says).max()?;
    let (span, field) = *first.iter().find(|x| says(x) == most)?;
    if (none + fits.len() - most) * 5 > fits.len() {
        return None;
    }
    let none = Turns {
        span,
        field,
        parts: vec![],
        k: 0,
        gap: 0,
        sisters: vec![],
    };
    let t = &places[i].flat.table;
    if t.body.is_empty() {
        return Some(none);
    }
    let (list, model) = parts(book, &places[i], span, field)?;
    let at = places[i].fields.iter().position(|x| *x == Some(field))?;
    let others: Vec<(usize, Vec<Stretch>, Model)> = order()
        .skip(1)
        .filter_map(|j| {
            let (v, m) = parts(book, &places[j], span, places[j].fields[at]?)?;
            Some((places[j].flat.sheet, v, m))
        })
        .collect();
    let other = || others.iter().find_map(|o| o.2);
    let end = ends_of(list.last()?).1;
    // the only total so far
    let alone = || Some((t.totals.iter().find(|r| **r > end)? - end, 1));
    let (k, gap) = model.or_else(other).or_else(alone)?;
    Some(Turns {
        parts: list,
        k,
        gap,
        sisters: others.into_iter().map(|o| (o.0, o.1)).collect(),
        ..none
    })
}
/// A formula of one part for the next: `from` and `to` are their records, `prev` those of the part before. What
/// pointed at the part before points at `last`, the part right before the new one.
fn next(f: &str, prev: Option<Ends>, from: Ends, to: Ends, last: Ends, k: u32) -> String {
    let one = |r: u32, second: bool| -> u32 {
        if r == from.0 && (from.0 != from.1 || !second) {
            to.0
        } else if r == from.1 {
            to.1
        } else if r > from.0 && r < from.1 {
            (r - from.0 + to.0).min(to.1)
        } else if r > from.1 && r <= from.1 + k {
            r - from.1 + to.1
        } else {
            match prev {
                Some(p) if r >= p.1 && r <= p.1 + k => r - p.1 + last.1,
                Some(p) if r >= p.0 && r < p.1 => (r - p.0 + last.0).min(last.1),
                _ => r,
            }
        }
    };
    formula::map_refs(f, |prefix, a, b| {
        if !prefix.is_empty() {
            return Some((a, b));
        }
        let go = |mut e: formula::End, second: bool| {
            e.row = e.row.map(|(r, fixed)| (one(r, second), fixed));
            e
        };
        Some((go(a, b.is_none()), b.map(|b| go(b, true))))
    })
}
/// Columns that number the rows, and what the first row of a new sheet gets: 1, or the next number after the last sheet.
pub(super) fn serials(book: &Book, places: &[Place]) -> BTreeMap<u32, f64> {
    let full = |p: &&Place| !p.flat.table.body.is_empty() && p.flat.cross.is_none();
    let lists: Vec<&Place> = places.iter().rev().filter(full).collect();
    // the newest with enough rows in its first part
    let first = |p: &Place| {
        let mut t = p.flat.table.clone();
        let block = t.body[0].section.clone();
        let total = t.totals.iter().copied().filter(|r| *r > t.body[0].r).min();
        t.body
            .retain(|l| l.section == block && total.is_none_or(|r| l.r < r));
        t
    };
    let Some((k, t)) = (0..lists.len())
        .map(|k| (k, first(lists[k])))
        .find(|(_, t)| t.body.len() >= 3)
    else {
        return BTreeMap::new();
    };
    let at = |p: &Place, r: Option<u32>, c: u32| {
        let x = book.sheets[p.flat.sheet].get(r?, c)?;
        x.value.as_f64()
    };
    let last = |p: &Place| p.flat.table.body.last().map(|l| l.r);
    let mut out = BTreeMap::new();
    for c in serial_columns(&book.sheets[lists[k].flat.sheet], &t) {
        let from = at(lists[k], Some(t.body[0].r), c);
        if from == Some(1.0) {
            out.insert(c, 1.0);
        } else if let Some(before) = lists.get(k + 1) {
            let on = at(before, last(before), c).map(|n| n + 1.0);
            if let (true, Some(n)) = (on == from, at(lists[0], last(lists[0]), c)) {
                out.insert(c, n + 1.0);
            }
        }
    }
    out
}
impl Job<'_> {
    /// Adds the records of one part. `Ok(false)`: the part before it only got its total, and the records still wait.
    pub(super) fn turn(
        &mut self,
        p: &Place,
        t: &Turns,
        start: NaiveDate,
        new: &[&Record],
    ) -> Result<bool, String> {
        const OLD: &str = "This list has a total after each period, and no part for the period of a new row. Add that part by hand first.";
        let last = t.parts.last().ok_or(OLD)?;
        if let Some(q) = t.parts.iter().find(|q| q.start == start) {
            let mut flat = p.flat.clone();
            flat.table.body = q.body.clone();
            // a short part does not show the formulas of its columns
            let all = t.parts.iter().rev().flat_map(|p| p.body.iter().rev());
            self.recent = all.take(30).map(|l| l.r).collect();
            let serial = serial_columns(&self.book.sheets[p.flat.sheet], &p.flat.table);
            self.serial = serial.into_iter().map(|c| (c, 1.0)).collect();
            let fields = p.fields.clone();
            let flat = &flat;
            self.list(&Place { flat, fields }, new)?;
            return Ok(true);
        }
        if start < last.start {
            return Err(OLD.into());
        }
        self.behind(p, t, start, new)
    }
    /// Closes the last part of the newest sheet, when its total still waits and the records go on a new sheet.
    pub(super) fn last_total(&mut self, p: &Place, t: &Turns) -> Result<bool, String> {
        let Some(last) = t.parts.last().filter(|q| !q.closed) else {
            return Ok(false);
        };
        let known = t.parts.len() > 1 || t.sisters.iter().any(|(_, v)| v[0].closed);
        if !known || t.k == 0 {
            return Ok(false);
        }
        self.behind(p, t, last.start, &[]).map(|_| true)
    }
    fn behind(
        &mut self,
        p: &Place,
        t: &Turns,
        start: NaiveDate,
        new: &[&Record],
    ) -> Result<bool, String> {
        const OLD: &str = "The last total of this list was not found. Add the part for the new rows by hand first.";
        let last = t.parts.last().ok_or(OLD)?;
        let i = p.flat.sheet;
        let mut s = self.open(i)?;
        let book = self.book;
        let sheet = &book.sheets[i];
        let (c1, c2) = ends(&p.flat.table).ok_or(OLD)?;
        let (k, at) = (t.k, ends_of(last));
        let before = |n: usize| t.parts.len().checked_sub(n).map(|q| &t.parts[q]);
        let name = self.head.sheets[i].0.clone();
        let shift = |from: u32, n: u32| {
            let more = sheet
                .rows
                .iter()
                .any(|x| x.r >= from && used(sheet, x.r, c1, c2));
            Shift {
                sheet: name.clone(),
                columns: false,
                at: from,
                n: if more { n as i64 } else { 0 },
                grow: n,
                first: ends_of(&t.parts[0]).0,
                lo: 0,
                hi: 16_383,
            }
        };
        if !last.closed {
            // the total of the part that ends here, after the one before it or the first of another sheet
            self.shift(i, &mut s, &shift(at.1 + 1, k));
            let theirs = || {
                let mut all = t.sisters.iter();
                all.find_map(|(j, v)| Some((*j, v.first().filter(|q| q.closed)?)))
            };
            let (j, q) = before(2).map(|q| (i, q)).or_else(theirs).ok_or(OLD)?;
            let from = (j, q, before(3).filter(|_| j == i));
            self.total(p, &mut s, t, from, (last.start, at), None)?;
            self.close(i, s);
            return Ok(false);
        }
        let n = new.len() as u32;
        let size = t.gap + n + k;
        self.shift(i, &mut s, &shift(at.1 + k + 1, size));
        let to = at.1 + k + 1 + t.gap;
        // the records, after the pattern of the last ones
        let model = s.rows.get(&at.1).cloned().unwrap_or_default();
        let all = t.parts.iter().rev().flat_map(|p| p.body.iter().rev());
        let recent: Vec<u32> = all.take(30).map(|l| l.r).collect();
        let table = Table {
            body: last.body.clone(),
            ..p.flat.table.clone()
        };
        let serial = serial_columns(sheet, &table);
        let pair = t.pair(i);
        let mut above: BTreeMap<u32, Value> = BTreeMap::new();
        for (q, cells) in values(p, new).into_iter().enumerate() {
            let r = to + q as u32;
            s.row(r).attrs = drop_hidden(&model.attrs);
            for c in c1..=c2 {
                let style = model.cells.get(&c).and_then(|x| x.style()).unwrap_or(0);
                let v = cells.iter().find(|v| v.0 == c).map(|v| v.1.clone());
                let v = v.unwrap_or_default();
                if let Some((f, r0)) = column_formula(sheet, &recent, c) {
                    let mut f1 = formula::shift(&f, r as i64 - r0 as i64, 0);
                    // the first line of a part goes on from the last line or the total before it
                    if let (0, Some((j, a, b))) = (q, pair) {
                        let row = ends_of(b).0;
                        let own = book.sheets[j].get(row, c);
                        let own = own.and_then(|x| x.formula.as_deref());
                        let plain = formula::relative(&f, r0, c);
                        if let Some(g) = own.filter(|g| formula::relative(g, row, c) != plain) {
                            f1 = carry(g, ends_of(a), row, at, to, k);
                        }
                    }
                    let inner = format!("<f>{}</f>", escape(&f1));
                    let attrs = style_attr(style);
                    s.put(r, c, CellX { attrs, inner });
                    if !v.is_blank() {
                        self.cached(&mut s, r, c, &v);
                    }
                    continue;
                }
                let v = if v.is_blank() && serial.contains(&c) {
                    let on = |r: u32| sheet.get(r, c).and_then(|x| x.value.as_f64());
                    let one = |(j, _, b): (usize, &Stretch, &Stretch)| {
                        let x = book.sheets[j].get(ends_of(b).0, c)?;
                        x.value.as_f64().map(|v| v == 1.0)
                    };
                    let again = pair.and_then(one) == Some(true);
                    let from = if again { 0.0 } else { on(at.1).unwrap_or(0.0) };
                    Value::Int(from as i64 + q as i64 + 1)
                } else {
                    v
                };
                // a day that is written once, or with a mark below
                let had = above.insert(c, v.clone());
                let v = match self.again.get(&c) {
                    Some(m) if had.as_ref() == Some(&v) && !v.is_blank() => match m.is_empty() {
                        true => Value::Null,
                        false => Value::text(m.as_str()),
                    },
                    _ => v,
                };
                if v.is_blank() && style == 0 {
                    continue;
                }
                let mut like = recent
                    .iter()
                    .filter_map(|q| sheet.get(*q, c))
                    .map(|x| &x.value);
                let like = like.find(|v| !v.is_blank()).cloned();
                let x = self.cell(&v, style, like.as_ref());
                s.put(r, c, x);
            }
        }
        self.total(
            p,
            &mut s,
            t,
            (i, last, before(2)),
            (start, (to, to + n - 1)),
            Some(new),
        )?;
        name_part(&mut s, at.1 + 1..=at.1 + k, to + n, at.1 + k + 1 + size);
        self.close(i, s);
        Ok(true)
    }
    /// Leaves only the first part of a copied sheet, empty, with its total.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn first_turn(
        &mut self,
        i: usize,
        t: &Turns,
        start: Option<NaiveDate>,
        tables: &[Table],
        s: &mut SheetX,
        pos: usize,
        flat: &mut Flat,
    ) -> Result<(), String> {
        const NO: &str = "The totals of the sheet to copy are not where they were expected, so no new sheet was made. Add the sheet by hand first.";
        let sheet = &self.book.sheets[i];
        let (c1, c2) = ends(&flat.table).ok_or(NO)?;
        let (one, last) = (&t.parts[0], &t.parts[t.parts.len() - 1]);
        let at = ends_of(one);
        let from = at.1 + t.k + 1;
        let to = ends_of(last).1 + if last.closed { t.k } else { 0 };
        // a list beside the parts would lose its rows
        let beside = tables.iter().any(|t| {
            ends(t).is_some_and(|(a, b)| b < c1 || a > c2)
                && t.body.iter().any(|l| l.r >= at.0 && l.r <= to)
        });
        if beside || !one.closed {
            return Err(NO.into());
        }
        let sh = Shift {
            sheet: self.head.sheets[pos].0.clone(),
            columns: false,
            at: from,
            n: -((to + 1 - from) as i64),
            grow: 0,
            first: at.0,
            lo: 0,
            hi: 16_383,
        };
        self.close(pos, s.clone());
        self.shift(pos, s, &sh);
        // the words of the total for the first part of the new sheet
        for off in 1..=t.k {
            let Some(row) = sheet.index.get(&(at.1 + off)) else {
                continue;
            };
            for raw in &sheet.rows[*row].cells {
                let (Value::Text(x), None, Some(start)) = (&raw.value, &raw.formula, start) else {
                    continue;
                };
                let said = t.said(self.book, i, off, raw.c);
                let v = Value::text(next_text(x, t.span, (one.start, start), &said, true));
                let x = self.cell(&v, raw.style, None);
                s.put(at.1 + off, raw.c, x);
            }
        }
        let only = Table {
            body: one.body.clone(),
            totals: vec![],
            ..flat.table.clone()
        };
        flat.table.body.clear();
        flat.table.totals = (at.1 + 1..=at.1 + t.k).collect();
        if let Some(g) = self.empty_list(&only, std::slice::from_ref(&only), s, pos) {
            g.follow(&mut flat.table);
        }
        Ok(())
    }
    /// Copies the total under one part for another: its formulas, words and typed figures.
    fn total(
        &mut self,
        p: &Place,
        s: &mut SheetX,
        t: &Turns,
        (source, from, prev): (usize, &Stretch, Option<&Stretch>),
        (start, to): (NaiveDate, Ends),
        new: Option<&[&Record]>,
    ) -> Result<(), String> {
        let book = self.book;
        let i = p.flat.sheet;
        let sheet = &book.sheets[source];
        let other = (source != i).then(|| self.open(source)).transpose()?;
        let (a, k) = (ends_of(from), t.k);
        let columns: Vec<u32> = p.flat.table.cols.iter().map(|c| c.c).collect();
        let rows = new.map(|new| values(p, new));
        let sum = |c: u32| -> f64 {
            let of = |v: &Vec<Vec<(u32, Value)>>| {
                let v = v.iter().flat_map(|r| r.iter().find(|x| x.0 == c));
                v.filter_map(|x| x.1.as_f64()).sum()
            };
            let own = || {
                let last = t.parts.last();
                last.map_or(0.0, |q| added(&book.sheets[i], &q.body, c))
            };
            rows.as_ref().map_or_else(own, of)
        };
        let count = new.map_or(t.parts.last().map_or(0, |q| q.body.len()), |n| n.len());
        for off in 1..=k {
            let row = other.as_ref().unwrap_or(s).rows.get(&(a.1 + off));
            let Some(row) = row.cloned() else {
                continue;
            };
            let q = to.1 + off;
            s.row(q).attrs = drop_hidden(&row.attrs);
            for (c, x) in row.cells {
                let raw = sheet.get(a.1 + off, c);
                let style = x.style().unwrap_or(0);
                if let Some(f) = raw.and_then(|x| x.formula.as_deref()) {
                    // the first part of a sheet does not show what a later one takes from it
                    let mut sisters = t.sisters.iter().filter(|_| prev.is_none() && source == i);
                    let sister = sisters.find_map(|(j, v)| {
                        let mut two = v.windows(2).rev();
                        two.find(|w| w[1].closed).map(|w| (*j, &w[0], &w[1]))
                    });
                    let theirs = sister.and_then(|(j, x, y)| {
                        let g = book.sheets[j].get(ends_of(y).1 + off, c)?;
                        let g = g.formula.as_deref().filter(|g| !g.contains('!'))?;
                        Some(next(g, Some(ends_of(x)), ends_of(y), to, a, k))
                    });
                    let own = || next(f, prev.map(ends_of), a, to, a, k);
                    let f = theirs.unwrap_or_else(own);
                    let inner = format!("<f>{}</f>", escape(&f));
                    s.put(
                        q,
                        c,
                        CellX {
                            attrs: style_attr(style),
                            inner,
                        },
                    );
                    continue;
                }
                let Some(raw) = raw.filter(|x| !x.value.is_blank()) else {
                    s.put(q, c, x);
                    continue;
                };
                let typed = raw.value.as_f64().filter(|v| {
                    let had = added(sheet, &from.body, c);
                    (v - had).abs() <= 0.011 + had.abs() * 1e-9 && columns.contains(&c)
                });
                if typed.is_some() && (new.is_none() || formula_in(sheet, &from.body, c)) {
                    // the results of the new rows are not known here
                    s.put(q, c, sum_of(c, to, style));
                    continue;
                }
                let v = match &raw.value {
                    Value::Text(x) => {
                        let said = t.said(book, i, off, c);
                        let x = next_text(x, t.span, (from.start, start), &said, source != i);
                        Some(Value::text(x))
                    }
                    Value::Date(d) => Some(Value::Date(start + (*d - from.start))),
                    v => {
                        if typed.is_some() {
                            Some(Value::Num((sum(c) * 1e6).round() / 1e6))
                        } else if v.as_f64() == Some(from.body.len() as f64) {
                            Some(Value::Int(count as i64))
                        } else {
                            None
                        }
                    }
                };
                if v.is_none() {
                    self.touched.notes.push(format!(
                        "{}!{}: the figure typed under the last total could not be worked out for the new one, so the cell was left blank.",
                        book.sheets[i].name,
                        formula::a1(q, c)
                    ));
                }
                let x = self.cell(&v.unwrap_or_default(), style, Some(&raw.value));
                s.put(q, c, x);
            }
        }
        let all = other.as_ref().unwrap_or(s).merges();
        let have = s.merges();
        let by = |r: u32| r - a.1 + to.1;
        let merges: Vec<[u32; 4]> = all
            .iter()
            .filter(|m| m[0] > a.1 && m[2] <= a.1 + k)
            .map(|m| [by(m[0]), m[1], by(m[2]), m[3]])
            .filter(|m| !have.contains(m))
            .collect();
        s.add_merges(&merges);
        Ok(())
    }
}
/// A grand total that names the parts one by one: `D9+D17` gets `+D25`, `SUM(D9,D17)` gets `,D25`.
fn name_part(s: &mut SheetX, old: std::ops::RangeInclusive<u32>, new: u32, from: u32) {
    let mut fixed = vec![];
    for (r, row) in s.rows.range(from..) {
        for (c, x) in &row.cells {
            let Some(f) = formula_of(&x.inner) else {
                continue;
            };
            let named = |o: &u32| {
                formula::parts(&f.text).iter().any(|p| match p {
                    formula::Part::Ref("", a, None) => {
                        a.row.map(|r| r.0) == Some(*o) && a.col.map(|v| v.0) == Some(*c)
                    }
                    _ => false,
                })
            };
            let Some(o) = old.clone().find(named) else {
                continue;
            };
            let (own, next) = (formula::a1(o, *c), formula::a1(new + o - old.start(), *c));
            let one = f.text.matches('(').count() == 1;
            let text = if f.text.ends_with(&own) && !f.text.contains(['*', '/', '(']) {
                format!("{}+{next}", f.text)
            } else if one
                && f.text.to_ascii_uppercase().starts_with("SUM(")
                && f.text.ends_with(&format!("{own})"))
            {
                format!("{},{next})", &f.text[..f.text.len() - 1])
            } else {
                continue;
            };
            let inner = format!("{}<f>{}</f>", &x.inner[..f.at.0], escape(&text));
            fixed.push((*r, *c, inner));
        }
    }
    for (r, c, inner) in fixed {
        if let Some(x) = s.row(r).cells.get_mut(&c) {
            x.inner = inner;
        }
        s.touched.insert((r, c), false);
    }
}
/// Whether the records hold formulas in a column.
pub(super) fn formula_in(sheet: &Sheet, body: &[Line], c: u32) -> bool {
    let recent: Vec<u32> = body.iter().rev().take(30).map(|l| l.r).collect();
    column_formula(sheet, &recent, c).is_some()
}
pub(super) fn added(sheet: &Sheet, body: &[Line], c: u32) -> f64 {
    let v = body
        .iter()
        .filter_map(|l| sheet.get(l.r, c)?.value.as_f64());
    v.sum()
}
/// A formula of the first record of a part, for the first record of the next: what it takes from the part before.
fn carry(f: &str, prev: Ends, row: u32, last: Ends, to: u32, k: u32) -> String {
    let one = |r: u32| match r {
        r if r == row => to,
        r if r >= prev.1 && r <= prev.1 + k => r - prev.1 + last.1,
        r if r == prev.0 => last.0,
        r => r,
    };
    formula::map_refs(f, |prefix, a, b| {
        let go = |mut e: formula::End| {
            e.row = e.row.map(|(r, fixed)| (one(r), fixed));
            e
        };
        match prefix.is_empty() {
            true => Some((go(a), b.map(go))),
            false => Some((a, b)),
        }
    })
}
/// `June total` for July, `Week 23` for the next week, `Total 1-15 June` for the first half of July. `said`: what the
/// totals so far say there, the newest first; `again`: the first of a new sheet.
fn next_text(
    x: &str,
    span: Span,
    (was, now): (NaiveDate, NaiveDate),
    said: &[(NaiveDate, String)],
    again: bool,
) -> String {
    // `May` is short and long: the other totals say which
    let names = |t: &String| {
        let low = t.to_lowercase();
        text::MONTHS.iter().any(|m| m.len() > 4 && low.contains(m))
    };
    let long = said.iter().any(|s| names(&s.1));
    let next = |x: &str, a, b, kind| rename(x, a, b, kind, long);
    // the same half or third of an earlier month
    if matches!(span, Span::Half | Span::Ten) {
        let like = said
            .iter()
            .find(|(d, t)| d.day() == now.day() && *d < now && !t.is_empty());
        if let Some((d, t)) = like {
            let first = |d: &NaiveDate| d.with_day(1).unwrap_or(*d);
            return next(t, first(d), first(&now), Period::Month).unwrap_or(t.clone());
        }
    }
    // `Week 3 total`, `Week 4 total`: a number that goes up, and is no date
    let digits = |x: &str| -> Vec<(usize, usize, i64)> {
        let mut out: Vec<(usize, usize, i64)> = vec![];
        for (i, c) in x.char_indices().filter(|c| c.1.is_ascii_digit()) {
            let d = c as i64 - '0' as i64;
            match out.last_mut() {
                Some(l) if l.1 == i => *l = (l.0, i + 1, l.2.saturating_mul(10).saturating_add(d)),
                _ => out.push((i, i + 1, d)),
            }
        }
        out
    };
    let date = |w: &[(NaiveDate, String)]| {
        next(&w[1].1, w[1].0, w[0].0, span.period()).as_ref() == Some(&w[0].1)
    };
    let dates = said.windows(2).all(date);
    let counts = said.windows(2).filter(|_| !dates).find_map(|w| {
        let (p, q) = (digits(&w[1].1), digits(&w[0].1));
        let on: Vec<usize> = (0..q.len().min(p.len()))
            .filter(|k| p[*k].2 != q[*k].2)
            .collect();
        let one = p.len() == q.len() && on.len() == 1 && q[on[0]].2 == p[on[0]].2 + 1;
        one.then(|| on[0])
    });
    if let Some((from, to, n)) = counts.and_then(|k| digits(x).get(k).copied()) {
        let n = if again { n } else { n + 1 };
        return format!("{}{n}{}", &x[..from], &x[to..]);
    }
    next(x, was, now, span.period()).unwrap_or(x.to_string())
}
