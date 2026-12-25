//! Puts records into a copy of a workbook, in place: everything that is not touched stays as it was.
use crate::calc::Touched;
use crate::cross::{heading, show};
use crate::detect::{Line, Table};
use crate::grid::{follow, formula_of, prefix_of, CellX, SheetX, Shift};
use crate::join::{self, align, Family, Flat, Period};
use crate::pack::{relation, rels_name, with_attr, Pack};
use crate::text::{self, readings};
use crate::xml::{escape, Kind, Scan};
use crate::{formula, Book, Format, Sheet};
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use model::{Record, Region, Value};
use std::collections::BTreeMap;

mod turns;

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Replace values that already stand in a day's cells. Without it only blank cells are filled.
    pub overwrite: bool,
}

/// Writes `new` (cells in the order of `region.fields`) into a copy of the workbook and returns the copy.
///
/// A list gets new rows with the look and formulas of its last row; a month that has no sheet yet gets a copy of the
/// latest one; a day that has no columns yet gets them. `Value::Null` leaves a cell to its formula, or blank.
pub fn write(
    book: &[u8],
    region: &Region,
    new: &[Record],
    options: &Options,
) -> Result<Vec<u8>, String> {
    write_with_notes(book, region, new, options).map(|x| x.0)
}
/// The same, and in plain words what a person has to look at: a count or number on a new sheet that belonged to the old
/// rows and could not be worked out for the new ones. Its cell is left blank.
pub fn write_with_notes(
    book: &[u8],
    region: &Region,
    new: &[Record],
    options: &Options,
) -> Result<(Vec<u8>, Vec<String>), String> {
    if new.is_empty() {
        return Ok((book.to_vec(), vec![]));
    }
    let mut bytes = book.to_vec();
    // one sheet at a time: each step reads the workbook again as the step before left it
    let mut left: Vec<&Record> = new.iter().collect();
    let mut rounds = 0;
    let mut made = None;
    let mut touched = Touched::default();
    while !left.is_empty() {
        rounds += 1;
        if rounds > 400 {
            return Err("The new rows did not fit into this workbook.".into());
        }
        let (next, rest, now) = step(&bytes, region, &left, options, made.take(), &mut touched)?;
        made = now;
        if rest.len() == left.len() && next == bytes {
            return Err("The new rows did not fit into this workbook.".into());
        }
        bytes = next;
        left = rest;
    }
    let (bytes, more) = crate::dress::dress(book, bytes, region, &mut touched)?;
    let mut notes = std::mem::take(&mut touched.notes);
    notes.extend(more);
    Ok((crate::calc::refresh(&bytes, &touched)?, notes))
}

/// A sheet that was just added, still empty: its layout is known and need not be read from it.
struct Made {
    name: String,
    day: NaiveDate,
    flat: Flat,
    fields: Vec<Option<usize>>,
    /// What the line over its first block says, when the list is cut into blocks.
    label: Option<(Vec<usize>, Vec<Value>)>,
    /// Further blocks with other names across, still empty too.
    others: Vec<(Flat, Vec<Option<usize>>)>,
}
type Step<'r> = (Vec<u8>, Vec<&'r Record>, Option<Made>);
/// A pay month that starts on the 26th: the first day that already belongs to the next sheet.
fn turn(f: &Flat) -> Option<u32> {
    let c = f.cross.as_ref().filter(|c| !c.months)?;
    let m = f.ctx.m?;
    let first = c.days.first()?.key.as_date()?;
    (first.month() != m && first.day() > 15).then(|| first.day())
}
/// The month whose sheet holds a day, as its first day.
fn month_of(day: NaiveDate, turn: Option<u32>) -> NaiveDate {
    let first = day.with_day(1).unwrap_or(day);
    if turn.is_some_and(|t| day.day() >= t) {
        first
            .checked_add_months(chrono::Months::new(1))
            .unwrap_or(first)
    } else {
        first
    }
}
/// The days of a sheet that holds a part of a month.
fn half(f: &Flat) -> Option<(u32, u32)> {
    f.period.as_ref().filter(|p| p.0 == Period::Month)?.1.days
}
/// The place of one list on one sheet.
struct Place<'a> {
    flat: &'a Flat,
    /// For each field of the region: the field of this list.
    fields: Vec<Option<usize>>,
}

/// Whether the record's name stands over a block with names across.
fn named(f: &Flat, fields: &[Option<usize>], r: &Record) -> bool {
    let of = |c: &crate::cross::Cross| {
        let k = fields.iter().position(|x| *x == Some(c.entity.len()))?;
        let name = text::norm(&show(&r.cells.get(k)?.value));
        Some(c.days.iter().any(|b| text::norm(&show(&b.key)) == name))
    };
    let c = f.cross.as_ref().filter(|c| c.name == "Group");
    c.and_then(of) == Some(true)
}
fn step<'r>(
    bytes: &[u8],
    region: &Region,
    new: &[&'r Record],
    options: &Options,
    mut made: Option<Made>,
    touched: &mut Touched,
) -> Result<Step<'r>, String> {
    let mut pack = Pack::open(bytes)?;
    let head = crate::xlsx::head(&mut pack.zip)?;
    let book = crate::read(&region.workbook, bytes);
    if let (Some(p), true) = (&book.problem, book.sheets.is_empty()) {
        return Err(p.clone());
    }
    let books = [book];
    let texts = |s: &Sheet| -> Vec<String> {
        let first = s.rows.iter().take(6).flat_map(|r| &r.cells);
        first
            .filter_map(|x| match &x.value {
                Value::Text(t) if t.len() < 90 => Some(t.to_string()),
                _ => None,
            })
            .chain([s.name.clone()])
            .collect()
    };
    let said: Vec<String> = books[0].sheets.iter().flat_map(texts).collect();
    text::learn_months(said.iter().map(|t| t.as_str()));
    let family = find(&books, region).ok_or("This list was not found in the workbook.")?;
    let mut places: Vec<Place> = family
        .parts
        .iter()
        .map(|(flat, map)| Place {
            flat,
            fields: fields_of(region, &family, flat, map),
        })
        .collect();
    if let Some(m) = &mut made {
        let at = books[0].sheets.iter().position(|s| s.name == m.name);
        m.flat.sheet = at.ok_or("The new sheet was not found again.")?;
        let sheet = m.flat.sheet;
        m.others.iter_mut().for_each(|o| o.0.sheet = sheet);
        // of blocks with names across the lowest that gets a record, so that the others stay where they are
        if !m.others.is_empty() {
            let mut all = std::mem::take(&mut m.others);
            all.push((m.flat.clone(), m.fields.clone()));
            all.sort_by_key(|(f, _)| (f.table.head, ends(&f.table)));
            let asked = |x: &(Flat, Vec<Option<usize>>)| new.iter().any(|r| named(&x.0, &x.1, r));
            let k = all.iter().rposition(asked).unwrap_or(0);
            (m.flat, m.fields) = all.remove(k);
            m.others = all;
        }
    }
    let made = made;
    if let Some(m) = &made {
        places.retain(|p| p.flat.sheet != m.flat.sheet);
        places.push(Place {
            flat: &m.flat,
            fields: m.fields.clone(),
        });
    }
    let mut job = Job {
        pack,
        head,
        book: &books[0],
        options,
        samples: BTreeMap::new(),
        forms: vec![],
        serial: BTreeMap::new(),
        again: BTreeMap::new(),
        recent: vec![],
        like: None,
        touched,
    };

    // which list the first record belongs to; all records of that list go with it
    let derived = region.fields.iter().position(|f| {
        let names = |k: &usize| {
            let g = &family.region.fields[*k].heading;
            !matches!(g.as_str(), "Date" | "Month" | "Sheet date" | "Sheet month")
                && text::norm(g) == text::norm(&f.heading)
        };
        f.derived
            && f.heading != "Section"
            && f.heading != "Group"
            && f.heading != "Sheet"
            && !family.said.iter().any(names)
    });
    let first = new[0];
    let day_of = |r: &Record| {
        derived
            .and_then(|i| r.cells.get(i))
            .and_then(|c| c.value.as_date())
    };
    let period = |r: &Record| -> Option<NaiveDate> {
        day_of(r).or_else(|| {
            // a month sheet, and only the row's own date to go by
            region
                .fields
                .iter()
                .enumerate()
                .filter(|(_, f)| !f.derived)
                .find_map(|(i, _)| r.cells.get(i)?.value.as_date())
        })
    };
    let kind = places[0].flat.period.as_ref().map(|p| p.0);
    let turn = places
        .iter()
        .find_map(|p| turn(p.flat))
        .filter(|_| kind == Some(Period::Month));
    // sheets for half a month: the row's own day says which
    let halves = places.iter().any(|p| half(p.flat).is_some());
    let own_day = |r: &Record| -> Option<u32> {
        let own = region.fields.iter().zip(&r.cells);
        own.filter(|(f, _)| !f.derived || f.heading == "Date")
            .find_map(|(_, c)| Some(c.value.as_date()?.day()))
    };
    let in_half = |f: &Flat, r: &Record| match (half(f), own_day(r)) {
        (Some((a, b)), Some(d)) => a <= d && (d <= b || b >= 28),
        _ => true,
    };
    // a sheet for each house: the row says which
    let by_sheet = region
        .fields
        .iter()
        .position(|f| f.derived && f.heading == "Sheet");
    let home = |r: &Record| -> Option<usize> {
        let day = period(r);
        let days = |p: &Place| p.flat.cross.as_ref().is_some_and(|c| c.name != "Group");
        if let Some(i) = by_sheet {
            let name = r.cells.get(i).map(|c| show(&c.value)).unwrap_or_default();
            let on = |p: &Place| books[0].sheets[p.flat.sheet].name.trim() == name.trim();
            return places.iter().rposition(on);
        }
        if places.iter().any(days) {
            let day = day?;
            let has = |p: &Place| {
                p.flat
                    .cross
                    .as_ref()
                    .is_some_and(|c| c.days.iter().any(|b| b.key == Value::Date(day)))
            };
            if let Some(i) = places.iter().position(has) {
                return Some(i);
            }
            if kind.is_none() && titles_differ(&places) {
                return places.iter().position(|p| {
                    p.flat.ctx.m == Some(day.month())
                        && p.flat.ctx.year_of(day.month()) == Some(day.year())
                });
            }
        }
        match kind {
            None => Some(places.len() - 1),
            Some(k) => {
                let day = if k == Period::Month {
                    month_of(day?, turn)
                } else {
                    day?
                };
                let on = |p: &Place| covers(p.flat, k, day) && in_half(p.flat, r);
                // names across in several blocks: the one with this name
                places
                    .iter()
                    .position(|p| on(p) && named(p.flat, &p.fields, r))
                    .or_else(|| places.iter().position(on))
            }
        }
    };
    let to = match &made {
        Some(_) => Some(places.len() - 1),
        None => home(first),
    };
    let at = |r: &Record| {
        period(r).map(|d| {
            if kind == Some(Period::Month) {
                month_of(d, turn)
            } else {
                d
            }
        })
    };
    let (mine, rest): (Vec<&Record>, Vec<&Record>) = new.iter().partition(|r| match &made {
        Some(m) => {
            same_sheet_new(kind, Some(m.day), at(r))
                && in_half(&m.flat, r)
                && (m.others.is_empty() || named(&m.flat, &m.fields, r))
                && m.label.as_ref().is_none_or(|(k, l)| said_by(r, k) == *l)
        }
        None => {
            let early = |r: &Record| own_day(r).map(|d| d < 16);
            let side = !halves || early(first) == early(r);
            home(r) == to && (to.is_some() || side && same_sheet_new(kind, at(first), at(r)))
        }
    });
    match to {
        Some(i) => {
            job.samples = samples(&books[0], &places, i);
            job.forms = measure_forms(&books[0], &places, i);
            job.again = again(&books[0], &places, i);
            if places[i].flat.table.body.is_empty() {
                job.serial = turns::serials(&books[0], &places);
                let to = &places[i].flat.table;
                let same = |p: &&Place| {
                    let t = &p.flat.table;
                    let names = |t: &Table| t.cols.iter().map(heading).collect::<Vec<_>>();
                    t.body.len() >= 4 && ends(t) == ends(to) && names(t) == names(to)
                };
                job.like = places.iter().rfind(same).map(|p| {
                    let rows = p.flat.table.body.iter().rev().take(30);
                    (p.flat.sheet, rows.map(|l| l.r).collect())
                });
            }
            if places[i].flat.cross.is_none() {
                job.left_out(region, &places[i], &mine);
                let keys = label_fields(&places, region, &family, i);
                if !keys.is_empty() && made.is_none() {
                    // the parts under one label row each; one label at a time
                    let label = said_by(mine[0], &keys);
                    let is = |r: &&Record| said_by(r, &keys) == label;
                    let (now, later): (Vec<&Record>, Vec<&Record>) =
                        mine.iter().partition(|r| is(r));
                    job.section(&places, i, &keys, &label, &now)?;
                    return Ok((job.finish()?, later.into_iter().chain(rest).collect(), None));
                }
            }
            if places[i].flat.cross.is_some() {
                if job.cross(&places[i], &mine)? {
                    return Ok((job.finish()?, new.to_vec(), None));
                }
                // the blocks that are still empty
                if let Some(m) = &made {
                    let same = |r: &&Record| same_sheet_new(kind, Some(m.day), at(r));
                    let mut left = m.others.clone();
                    left.retain(|o| {
                        rest.iter()
                            .filter(|r| same(r))
                            .any(|r| named(&o.0, &o.1, r))
                    });
                    if let Some((flat, fields)) = left.pop() {
                        let next = Made {
                            name: m.name.clone(),
                            day: m.day,
                            flat,
                            fields,
                            label: None,
                            others: left,
                        };
                        return Ok((job.finish()?, rest, Some(next)));
                    }
                }
            } else {
                // a total after each month or week: one of them at a time, the earliest first
                if let Some(t) = turns::turns(&books[0], &places, i) {
                    let p = &places[i];
                    let of = |r: &Record| t.start(p, r).or(t.parts.last().map(|q| q.start));
                    let start = mine.iter().filter_map(|r| of(r)).min();
                    let (now, later): (Vec<&Record>, Vec<&Record>) =
                        mine.iter().partition(|r| of(r) == start || of(r).is_none());
                    match start {
                        Some(start) if !t.parts.is_empty() => {
                            if !job.turn(p, &t, start, &now)? {
                                return Ok((job.finish()?, new.to_vec(), None));
                            }
                        }
                        _ => job.list(p, &now)?,
                    }
                    return Ok((job.finish()?, later.into_iter().chain(rest).collect(), None));
                }
                job.list(&places[i], &mine)?;
            }
            Ok((job.finish()?, rest, None))
        }
        None => {
            let day = period(first).ok_or("A new row has no date, so its sheet is not known.")?;
            let day = if kind == Some(Period::Month) {
                month_of(day, turn)
            } else {
                day
            };
            let day = if kind == Some(Period::Month) {
                month_of(day, turn)
            } else {
                day
            };
            if by_sheet.is_some() {
                return Err("A new row names a sheet that is not in this workbook.".into());
            }
            let Some(kind) = kind else {
                return Err("The day of a new row has no place in this workbook.".into());
            };
            let days: Vec<NaiveDate> = mine.iter().filter_map(|r| day_of(r)).collect();
            let keys = match places.iter().any(|p| p.flat.cross.is_some()) {
                true => vec![],
                false => (0..places.len())
                    .map(|i| label_fields(&places, region, &family, i))
                    .find(|k| !k.is_empty())
                    .unwrap_or_default(),
            };
            let label = (!keys.is_empty()).then(|| (keys.clone(), said_by(first, &keys)));
            // the sheet before it ends with a total
            if made.is_none() {
                let all = (0..places.len())
                    .filter_map(|k| turns::turns(&books[0], &places, k).map(|t| (k, t)));
                let last = |t: &turns::Turns| t.parts.last().map(|q| q.start);
                let newest = all
                    .filter(|(_, t)| last(t).is_some())
                    .max_by_key(|(_, t)| last(t));
                if let Some((k, t)) = newest.filter(|(k, t)| t.start(&places[*k], first) > last(t))
                {
                    if job.last_total(&places[k], &t)? {
                        return Ok((job.finish()?, new.to_vec(), None));
                    }
                }
            }
            let fits: Vec<bool> = places.iter().map(|p| in_half(p.flat, first)).collect();
            let (name, k, flat, others) =
                job.new_sheet(&places, &family, kind, day, &days, &label, &fits, &mine)?;
            // a sheet with several lists across is read again
            let plain = label.is_some()
                || places
                    .iter()
                    .filter(|p| p.flat.sheet == places[k].flat.sheet)
                    .count()
                    == others.len() + 1;
            let made = plain.then(|| Made {
                name,
                day,
                flat,
                fields: places[k].fields.clone(),
                label,
                others: others
                    .into_iter()
                    .map(|(k, f)| (f, places[k].fields.clone()))
                    .collect(),
            });
            Ok((job.finish()?, new.to_vec(), made))
        }
    }
}
/// Rows that were taken out of a sheet, in some columns or in all.
struct Gone {
    at: u32,
    n: u32,
    lo: u32,
    hi: u32,
}
impl Gone {
    fn follow(&self, t: &mut Table) {
        if ends(t).is_none_or(|(a, b)| a < self.lo || b > self.hi) {
            return;
        }
        let up = |r: u32| {
            if r >= self.at + self.n {
                r - self.n
            } else {
                r.min(self.at)
            }
        };
        t.head = t.head.map(|h| (up(h.0), up(h.1)));
        t.body.iter_mut().for_each(|l| l.r = up(l.r));
        t.totals.retain(|r| *r < self.at || *r >= self.at + self.n);
        t.totals.iter_mut().for_each(|r| *r = up(*r));
        t.last_seen = up(t.last_seen);
    }
}
/// The values of new records by column.
fn values(p: &Place, new: &[&Record]) -> Vec<Vec<(u32, Value)>> {
    new.iter()
        .map(|r| {
            p.fields
                .iter()
                .zip(&r.cells)
                .filter_map(|(f, c)| {
                    let h = &p.flat.fields[(*f)?];
                    (!h.derived).then(|| (h.c, c.value.clone()))
                })
                .collect()
        })
        .collect()
}
/// The fields of the region that say under which line a record stands, when the list is cut into blocks.
fn label_fields(places: &[Place], region: &Region, family: &Family, i: usize) -> Vec<usize> {
    let on = places
        .iter()
        .filter(|p| p.flat.sheet == places[i].flat.sheet);
    if on.count() < 2 && places[i].flat.said.is_empty() {
        return vec![];
    }
    region
        .fields
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            f.derived
                && family.said.iter().any(|k| {
                    text::norm(&family.region.fields[*k].heading) == text::norm(&f.heading)
                })
        })
        .map(|(i, _)| i)
        .collect()
}
/// A block of a list: its place, what the line over it says, and its records.
struct Part<'p, 'f> {
    place: &'p Place<'f>,
    label: Vec<Value>,
    body: Vec<Line>,
}
/// Where a block stands: its line, first and last record, rows of totals, and free rows above it.
struct Shape {
    start: u32,
    first: u32,
    end: u32,
    k: u32,
    gap: u32,
}
/// Every block of a sheet, from the top.
fn parts_of<'p, 'f>(places: &'p [Place<'f>], keys: &[usize], sheet: usize) -> Vec<Part<'p, 'f>> {
    let mut parts: Vec<Part> = vec![];
    for p in places.iter().filter(|p| p.flat.sheet == sheet) {
        for l in &p.flat.table.body {
            let label = label_of(p, keys, Some(l.r));
            match parts.last_mut() {
                Some(q) if std::ptr::eq(q.place, p) && q.label == label => q.body.push(l.clone()),
                _ => parts.push(Part {
                    place: p,
                    label,
                    body: vec![l.clone()],
                }),
            }
        }
    }
    parts.sort_by_key(|p| p.body[0].r);
    parts
}
pub(crate) fn used(sheet: &Sheet, r: u32, c1: u32, c2: u32) -> bool {
    (c1..=c2).any(|c| {
        sheet
            .get(r, c)
            .is_some_and(|x| !x.value.is_blank() || x.formula.is_some())
    })
}
/// The text of a line over a block, for another day or name. Marks in `done` which of them it held.
fn relabel(
    raw: &Value,
    was: &[Value],
    new: &[Value],
    ctx: &crate::cross::Ctx,
    done: &mut [bool],
) -> Option<Value> {
    let days: Vec<usize> = (0..was.len())
        .filter(|i| was[*i].as_date().is_some() && new[*i].as_date().is_some())
        .collect();
    // from one day to another: each half for itself
    if let (Value::Text(t), [i, j]) = (raw, days.as_slice()) {
        let at = crate::blocks::between(t, ctx)?;
        let mut half = |k: usize, s: &str| {
            let mut one = [false];
            let v = relabel(&Value::text(s), &was[k..=k], &new[k..=k], ctx, &mut one)?;
            done[k] |= one[0];
            Some(show(&v))
        };
        let (a, b) = (half(*i, &t[..at])?, half(*j, t[at..].trim_start())?);
        return Some(Value::text(format!("{a} {b}")));
    }
    let day = days.first().copied();
    let name = (0..was.len()).find(|i| matches!(was[*i], Value::Text(_)) && !new[*i].is_blank());
    match raw {
        Value::Date(_) | Value::DateTime(_) => {
            let i = day?;
            done[i] = true;
            Some(Value::Date(new[i].as_date()?))
        }
        Value::Text(t) => {
            let mut changed = false;
            let mut date = |s: &str, done: &mut [bool]| -> String {
                let Some(i) = day else { return s.to_string() };
                let (Some(old), Some(to)) = (was[i].as_date(), new[i].as_date()) else {
                    return s.to_string();
                };
                let m = crate::blocks::mark(&Value::text(s), ctx);
                let (old, kind) = match (m.day, m.month) {
                    (Some(d), _) => (d, Period::Day),
                    (None, Some(m)) if m == old => (m, Period::Month),
                    _ => return s.to_string(),
                };
                match rename(s, old, to, kind, false) {
                    Some(n) => {
                        done[i] = true;
                        changed = true;
                        n
                    }
                    None => s.to_string(),
                }
            };
            let own = name.map(|i| (i, show(&was[i]), show(&new[i])));
            let out = match own {
                Some((i, o, n)) if !o.is_empty() && t.contains(&o) => {
                    let at = t.find(&o)?;
                    done[i] = true;
                    let (a, b) = (date(&t[..at], done), date(&t[at + o.len()..], done));
                    changed = true;
                    format!("{a}{n}{b}")
                }
                Some((i, o, n)) if text::norm(t) == text::norm(&o) => {
                    done[i] = true;
                    changed = true;
                    n
                }
                _ => date(t, done),
            };
            changed.then(|| Value::text(out))
        }
        _ => None,
    }
}
fn said_by(r: &Record, keys: &[usize]) -> Vec<Value> {
    keys.iter()
        .map(|k| r.cells.get(*k).map(|c| c.value.clone()).unwrap_or_default())
        .collect()
}
/// What the line over a record says, in the order of `keys`.
fn label_of(p: &Place, keys: &[usize], row: Option<u32>) -> Vec<Value> {
    let own = row.and_then(|r| p.flat.marks.get(&r));
    let all: Vec<&Value> = own.into_iter().flatten().chain(&p.flat.over).collect();
    // without a record the values of the rows are not known, only those over the list
    let skip = p.flat.said.len() - all.len().min(p.flat.said.len());
    keys.iter()
        .map(|k| {
            p.fields[*k]
                .and_then(|j| p.flat.said.iter().position(|s| *s == j))
                .and_then(|s| all.get(s.checked_sub(skip)?))
                .map_or(Value::Null, |v| (*v).clone())
        })
        .collect()
}
/// `D5+H5` with the cell of the next day behind the one of the last. `None` when the days are not named one by one.
fn one_more(f: &str, days: (u32, u32), width: u32, by: i64) -> Option<String> {
    let parts = formula::parts(f);
    let col = |p: &formula::Part| match p {
        formula::Part::Ref("", a, None) => Some((a.col?.0, a.row?.0)),
        _ => None,
    };
    let sign = |p: Option<&formula::Part>| match p {
        Some(formula::Part::Other(s)) if matches!(s.trim(), "+" | ",") => Some(s.to_string()),
        _ => None,
    };
    let k = (2..parts.len()).find(|k| {
        let on = |k: usize| parts.get(k).and_then(col);
        let (Some((c, r)), Some((d, q))) = (on(*k), on(k - 2)) else {
            return false;
        };
        (days.0..=days.1).contains(&c)
            && d + width == c
            && q == r
            && sign(parts.get(k - 1)).is_some()
    })?;
    let (c, r) = col(&parts[k])?;
    let next = (c as i64 + by) as u32;
    if parts.iter().any(|p| col(p) == Some((next, r))) {
        return None;
    }
    let mut out = String::new();
    for (i, p) in parts.into_iter().enumerate() {
        match p {
            formula::Part::Other(s) => out.push_str(s),
            formula::Part::Ref(prefix, a, b) => {
                out.push_str(prefix);
                out.push_str(&formula::map_refs("A1", |_, _, _| Some((a, b))));
            }
        }
        if i == k {
            let s = formula::parts(f);
            out.push_str(&sign(s.get(k - 1))?);
            out.push_str(&formula::a1(r, next));
        }
    }
    Some(out)
}
/// A formula that shows an error while its cells are still blank.
fn risky(f: &str) -> bool {
    f.contains('/') && !f.to_ascii_uppercase().contains("IF")
}
fn measure_forms(book: &Book, places: &[Place], i: usize) -> Vec<Option<(String, u32, u32)>> {
    let own = &places[i];
    let Some(x) = &own.flat.cross else {
        return vec![];
    };
    let order =
        || std::iter::once(own).chain(places.iter().rev().filter(|p| !std::ptr::eq(*p, own)));
    (0..x.measures.len())
        .map(|m| {
            let k = own
                .fields
                .iter()
                .position(|f| *f == Some(x.entity.len() + 1 + m))?;
            order().find_map(|p| {
                let y = p.flat.cross.as_ref()?;
                let j = p.fields[k]?.checked_sub(y.entity.len() + 1)?;
                let sheet = &book.sheets[p.flat.sheet];
                let cells = || {
                    y.days
                        .iter()
                        .filter_map(|b| (*b.cols.get(j)?).map(|c| p.flat.table.cols[c].c))
                        .flat_map(|c| {
                            p.flat
                                .table
                                .body
                                .iter()
                                .filter_map(move |l| sheet.get(l.r, c).map(|x| (l.r, c, x)))
                        })
                        .filter(|x| !x.2.value.is_blank() || x.2.formula.is_some())
                };
                let (all, with) = (
                    cells().count(),
                    cells().filter(|x| x.2.formula.is_some()).count(),
                );
                if with * 2 <= all || with == 0 {
                    return None;
                }
                cells().find_map(|(r, c, x)| Some((x.formula.as_ref()?.to_string(), r, c)))
            })
        })
        .collect()
}
/// How the newest sheet writes a value that is the same as the one above: with a mark, or not at all (blank). Columns
/// that write it in full are left out.
fn again(book: &Book, places: &[Place], i: usize) -> BTreeMap<u32, String> {
    let mut out = BTreeMap::new();
    if places[i].flat.cross.is_some() {
        return out;
    }
    for k in 0..places[i].fields.len() {
        let column = |p: &Place| {
            let h = p.flat.fields.get(p.fields[k]?)?;
            (!h.derived).then_some(h.c)
        };
        let Some(own) = column(&places[i]) else {
            continue;
        };
        let order = std::iter::once(i).chain((0..places.len()).rev().filter(|j| *j != i));
        for p in order.map(|j| &places[j]) {
            let Some(c) = column(p) else { continue };
            if p.flat.once.contains(&c) {
                out.insert(own, String::new());
                break;
            }
            let sheet = &book.sheets[p.flat.sheet];
            let at = |r: u32| sheet.get(r, c).filter(|x| !x.value.is_blank());
            let body = &p.flat.table.body;
            let same = body.windows(2).filter(|w| {
                let (a, b) = (at(w[0].r), at(w[1].r));
                w[0].r + 1 == w[1].r && a.zip(b).is_some_and(|(a, b)| a.value == b.value)
            });
            let marks: Vec<Option<&String>> = same.map(|w| sheet.marks.get(&(w[1].r, c))).collect();
            if marks.len() < 3 {
                continue;
            }
            // the one used last, where it is the rule
            let with = marks.iter().flatten().count();
            if let Some(m) = marks.iter().rev().flatten().next() {
                if with * 10 >= marks.len() * 8 {
                    out.insert(own, m.to_string());
                }
            }
            break;
        }
    }
    out
}
fn samples(book: &Book, places: &[Place], i: usize) -> BTreeMap<u32, Value> {
    let mut out = BTreeMap::new();
    if places[i].flat.cross.is_some() || !places[i].flat.table.body.is_empty() {
        return out;
    }
    for k in 0..places[i].fields.len() {
        let Some(c) = places[i].fields[k]
            .map(|j| &places[i].flat.fields[j])
            .filter(|h| !h.derived)
            .map(|h| h.c)
        else {
            continue;
        };
        let found = places
            .iter()
            .rev()
            .filter(|p| !p.flat.table.body.is_empty())
            .find_map(|p| {
                let j = p.fields[k]?;
                {
                    let c = p.flat.fields.get(j)?.c;
                    p.flat.table.body.iter().rev().find_map(|l| {
                        book.sheets[p.flat.sheet]
                            .get(l.r, c)
                            .map(|x| x.value.clone())
                            .filter(|v| !v.is_blank())
                    })
                }
            });
        if let Some(v) = found {
            out.insert(c, v);
        }
    }
    out
}
fn titles_differ(p: &[Place]) -> bool {
    p.len() > 1
}
fn same_sheet_new(kind: Option<Period>, a: Option<NaiveDate>, b: Option<NaiveDate>) -> bool {
    match (kind, a, b) {
        (Some(Period::Month), Some(a), Some(b)) => (a.year(), a.month()) == (b.year(), b.month()),
        (Some(Period::Year), Some(a), Some(b)) => a.year() == b.year(),
        (Some(Period::Week), Some(a), Some(b)) => a.iso_week() == b.iso_week(),
        _ => a == b,
    }
}
fn covers(f: &Flat, kind: Period, day: NaiveDate) -> bool {
    let c = &f.ctx;
    match kind {
        Period::Day => c.day() == Some(day),
        Period::Month => {
            let until = f.period.as_ref().and_then(|p| p.1.until);
            let of = |y: i32, m: u32| y * 12 + m as i32 - 1;
            let own = c.m.and_then(|m| Some(of(c.year_of(m)?, m)));
            let day = of(day.year(), day.month());
            let last = own.map(|a| match (until, c.m) {
                (Some(99), _) => i32::MAX,
                (Some(u), Some(m)) => a + (u as i32 + 12 - m as i32) % 12,
                _ => a,
            });
            own.is_some_and(|a| a <= day) && last.is_some_and(|b| day <= b)
        }
        Period::Year => c.y == Some(day.year()),
        Period::Week => match (c.day(), c.week) {
            (Some(d), _) => day >= d && day < d + Duration::days(7),
            (None, Some(w)) => {
                day.iso_week().week() == w && c.y.is_none_or(|y| y == day.iso_week().year())
            }
            _ => false,
        },
    }
}
pub(crate) fn find(books: &[Book], region: &Region) -> Option<Family> {
    let mut all = join::families(books);
    if let Some(i) = all.iter().position(|f| f.region.id == region.id) {
        return Some(all.swap_remove(i));
    }
    let names = |r: &Region| {
        r.fields
            .iter()
            .filter(|f| !f.derived)
            .map(|f| f.heading.clone())
            .collect::<Vec<_>>()
    };
    let want = names(region);
    let score = |f: &Family| {
        let have = names(&f.region);
        let hits = align(&have, &want).iter().flatten().count();
        hits as f64 / want.len().max(have.len()).max(1) as f64
    };
    let i = (0..all.len()).max_by(|a, b| score(&all[*a]).total_cmp(&score(&all[*b])))?;
    (score(&all[i]) >= 0.7).then(|| all.swap_remove(i))
}
/// Field of the list for each field of the region.
fn fields_of(region: &Region, family: &Family, flat: &Flat, map: &[usize]) -> Vec<Option<usize>> {
    let names = |r: &Region| {
        r.fields
            .iter()
            .map(|f| f.heading.clone())
            .collect::<Vec<_>>()
    };
    let to = align(&names(&family.region), &names(region));
    let same = names(region) == names(&family.region);
    (0..region.fields.len())
        .map(|i| {
            let k = if same { Some(i) } else { to[i] }?;
            map.iter()
                .position(|m| *m == k)
                .filter(|j| *j < flat.fields.len())
        })
        .collect()
}

struct Job<'a> {
    pack: Pack<'a>,
    head: crate::xlsx::Head,
    book: &'a Book,
    options: &'a Options,
    /// What the same columns hold on the other sheets, for a sheet that is still empty.
    samples: BTreeMap<u32, Value>,
    /// For each measure of a list with days across: the formula most of its cells hold, and where one stands.
    forms: Vec<Option<(String, u32, u32)>>,
    /// Columns that number the rows, as the other sheets show, for a sheet that is still empty, and the number its
    /// first row gets.
    serial: BTreeMap<u32, f64>,
    /// Columns whose repeated values the newest sheet writes as a mark, or leaves blank.
    again: BTreeMap<u32, String>,
    /// Records that show the formulas of the columns, when the list itself has too few.
    recent: Vec<u32>,
    /// The same for a new sheet: the sheet it was made after, and its records.
    like: Option<(usize, Vec<u32>)>,
    touched: &'a mut Touched,
}
impl Job<'_> {
    fn sheet_part(&self, i: usize) -> String {
        self.head.sheets[i].1.clone()
    }
    fn open(&mut self, i: usize) -> Result<SheetX, String> {
        let part = self.sheet_part(i);
        let x = self
            .pack
            .get(&part)
            .ok_or("A sheet of the workbook could not be read.")?;
        let mut s = SheetX::parse(&x).ok_or("A sheet of the workbook could not be read.")?;
        s.touched = self.touched.cells.get(&part).cloned().unwrap_or_default();
        Ok(s)
    }
    fn close(&mut self, i: usize, mut s: SheetX) {
        s.set_dimension();
        let part = self.sheet_part(i);
        self.pack.set(&part, s.text());
        self.touched.cells.insert(part, s.touched);
    }
    /// Applies a shift everywhere it is felt. The changed sheet itself comes in open and goes out open.
    fn shift(&mut self, i: usize, s: &mut SheetX, sh: &Shift) {
        let name = self.head.sheets[i].0.clone();
        s.shift(sh, &name);
        for k in 0..self.head.sheets.len() {
            if k == i {
                continue;
            }
            let part = self.sheet_part(k);
            let Some(x) = self.pack.get(&part) else {
                continue;
            };
            if !mentions(&x, &sh.sheet) {
                continue;
            }
            if let Some(mut o) = SheetX::parse(&x) {
                let other = self.head.sheets[k].0.clone();
                o.shift(sh, &other);
                let t = o.text();
                if t != x {
                    self.pack.set(&part, t);
                }
            }
        }
        // names, filters and print areas
        let wb = self.head.part.clone();
        if let Some(x) = self.pack.get(&wb) {
            let t = follow(&x, sh, "", false);
            if t != x {
                self.pack.set(&wb, t);
            }
        }
        let own = self.sheet_part(i);
        for r in self.pack.rels(&own) {
            match r.kind.as_str() {
                "table" | "comments" | "threadedComment" => {
                    if let Some(x) = self.pack.get(&r.target) {
                        let t = follow(&x, sh, &name, true);
                        if t != x {
                            self.pack.set(&r.target, t);
                        }
                    }
                }
                "drawing" | "vmlDrawing" => {
                    if let Some(x) = self.pack.get(&r.target) {
                        let t = anchors(&x, sh);
                        if t != x {
                            self.pack.set(&r.target, t);
                        }
                    }
                }
                _ => {}
            }
        }
        for part in self.pack.names() {
            let chart = part.starts_with("xl/charts/chart")
                || part.starts_with("xl/pivotCache/pivotCacheDefinition");
            if !chart || !part.ends_with(".xml") {
                continue;
            }
            if let Some(x) = self.pack.get(&part) {
                let t = if part.contains("pivotCache") {
                    pivot_source(&x, sh)
                } else {
                    follow(&x, sh, "", false)
                };
                if t != x {
                    self.pack.set(&part, t);
                }
            }
        }
    }
    fn finish(mut self) -> Result<Vec<u8>, String> {
        let wb = self.head.part.clone();
        // the stored order of calculation is no longer true; Excel makes a new one
        if let Some(r) = self
            .pack
            .rels(&wb)
            .into_iter()
            .find(|r| r.kind == "calcChain")
        {
            self.pack.drop_part(&r.target, &wb);
        }
        if let Some(x) = self.pack.get(&wb) {
            self.pack.set(&wb, recalculate(&x));
        }
        self.pack.save()
    }

    // ------------------------------------------------------------ lists
    fn list(&mut self, p: &Place, new: &[&Record]) -> Result<(), String> {
        let rows = values(p, new);
        let i = p.flat.sheet;
        let mut s = self.open(i)?;
        let at = self.append(p.flat, &mut s, &rows, &|_| false)?;
        self.typed_totals(p.flat, &mut s, &rows, &at);
        self.close(i, s);
        Ok(())
    }

    /// Says which columns of the new rows the sheet does not have.
    fn left_out(&mut self, region: &Region, p: &Place, new: &[&Record]) {
        for (k, f) in region.fields.iter().enumerate() {
            let has = |r: &&Record| r.cells.get(k).is_some_and(|c| !c.value.is_blank());
            if f.derived || p.fields[k].is_some() || !new.iter().any(has) {
                continue;
            }
            let note = format!(
                "{}: this sheet has no column \"{}\", so what the new rows say there was not written.",
                self.book.sheets[p.flat.sheet].name, f.heading
            );
            if !self.touched.notes.contains(&note) {
                self.touched.notes.push(note);
            }
        }
    }

    /// A total under the list that was typed, not a formula, adds up the new rows too.
    fn typed_totals(&mut self, f: &Flat, s: &mut SheetX, rows: &[Vec<(u32, Value)>], at: &[u32]) {
        let sheet = &self.book.sheets[f.sheet];
        let (Some(last), Some(new)) = (f.table.body.last(), at.last()) else {
            return;
        };
        // the first total under them; it moved down as far as the rows did not fit
        let under = f.table.totals.iter().copied().filter(|r| *r > last.r);
        let Some(r) = under.min() else { return };
        let Some(k) = sheet.index.get(&r) else { return };
        let row = &sheet.rows[*k].cells;
        let same = |q: &u32| {
            q > new
                && row.iter().filter(|x| !x.value.is_blank()).all(|x| {
                    s.cell(*q, x.c)
                        .is_some_and(|y| y.has_formula() == x.formula.is_some() && !y.is_empty())
                })
        };
        let Some(to) = (r..=r + at.len() as u32).find(same) else {
            return;
        };
        for c in &f.table.cols {
            let typed = sheet.get(r, c.c).filter(|x| x.formula.is_none());
            let Some((raw, v)) = typed.and_then(|x| Some((x, x.value.as_f64()?))) else {
                continue;
            };
            let had = turns::added(sheet, &f.table.body, c.c);
            let more = rows.iter().flat_map(|r| r.iter().find(|x| x.0 == c.c));
            let more: f64 = more.filter_map(|x| x.1.as_f64()).sum();
            if (v - had).abs() <= 0.011 + had.abs() * 1e-9 {
                let like = self.like.as_ref().filter(|_| f.table.body.is_empty());
                let like = like.is_some_and(|(j, rows)| {
                    column_formula(&self.book.sheets[*j], rows, c.c).is_some()
                });
                if like || turns::formula_in(sheet, &f.table.body, c.c) {
                    // the results of the new rows are not known here
                    s.put(to, c.c, sum_of(c.c, (f.table.body[0].r, *new), raw.style));
                    continue;
                }
                let v = Value::Num(((v + more) * 1e6).round() / 1e6);
                let x = self.cell(&v, raw.style, Some(&raw.value));
                s.put(to, c.c, x);
            } else {
                self.touched.notes.push(format!(
                    "{}!{}: this total was typed and is not a formula, so it does not hold the new rows.",
                    sheet.name,
                    formula::a1(to, c.c)
                ));
            }
        }
    }
    /// Where block `at` of a sheet stands, or `None` when there is no line over it.
    fn shape(&self, places: &[Place], keys: &[usize], parts: &[Part], at: usize) -> Option<Shape> {
        let part = &parts[at];
        let flat = part.place.flat;
        let sheet = &self.book.sheets[flat.sheet];
        // a column that is still empty on this sheet can hold the line over the block
        let all = places.iter().filter_map(|p| ends(&p.flat.table));
        let (c1, c2) = all.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))?;
        let is_total = |r: u32| parts.iter().any(|p| p.place.flat.table.totals.contains(&r));
        let after = |p: &Part| {
            let end = p.body[p.body.len() - 1].r + 1;
            let n = (end..).take_while(|r| is_total(*r)).count() as u32;
            // lines right under the total, with a free row before the next block, belong to it too
            let next = parts.iter().map(|q| q.body[0].r).filter(|r| *r >= end);
            let next = next.min().unwrap_or(u32::MAX);
            let more = (end + n..next)
                .take_while(|r| used(sheet, *r, c1, c2))
                .count() as u32;
            if n > 0 && end + n + more < next {
                n + more
            } else {
                n
            }
        };
        let first = part.body[0].r;
        let end = part.body[part.body.len() - 1].r;
        let k = parts.iter().map(after).min().unwrap_or(0);
        let floor = at.checked_sub(1).map(|q| {
            let q = &parts[q];
            q.body[q.body.len() - 1].r + after(q)
        });
        let limit = match floor {
            Some(f) => f + 1,
            None => {
                let under = flat.table.body.first().is_some_and(|l| l.section.is_some());
                let head = flat.table.head.filter(|_| under).map_or(0, |h| h.1 + 1);
                // the first block of a sheet can have the title of the sheet right above its line
                let lead = self.model(places, keys, flat.sheet).map(|m| m.0);
                head.max(lead.map_or(0, |n| first.saturating_sub(n)))
            }
        };
        // up to the label row, with the headings repeated under it
        let mut start = first;
        while start > limit && used(sheet, start - 1, c1, c2) {
            start -= 1;
        }
        let gap = match floor {
            Some(f) => start.saturating_sub(f + 1).min(5),
            None => self
                .model(places, keys, flat.sheet)
                .map_or(if k > 0 { 1 } else { 0 }, |m| m.1),
        };
        (start < first).then_some(Shape {
            start,
            first,
            end,
            k,
            gap,
        })
    }
    /// Rows from the line of a block to its first record, and free rows above it, as the second and
    /// later blocks show: of this sheet, or else of another one.
    fn model(&self, places: &[Place], keys: &[usize], sheet: usize) -> Option<(u32, u32)> {
        let mut sheets: Vec<usize> = places.iter().map(|p| p.flat.sheet).collect();
        sheets.sort_unstable();
        sheets.dedup();
        sheets.sort_by_key(|s| (*s != sheet, std::cmp::Reverse(*s)));
        sheets.into_iter().find_map(|s| {
            let parts = parts_of(places, keys, s);
            (1..parts.len())
                .filter_map(|i| self.shape(places, keys, &parts, i))
                .map(|x| (x.first - x.start, x.gap))
                .min()
        })
    }

    /// Adds records under their label row; a new label gets a copy of the last part.
    fn section(
        &mut self,
        places: &[Place],
        home: usize,
        keys: &[usize],
        label: &[Value],
        new: &[&Record],
    ) -> Result<(), String> {
        let i = places[home].flat.sheet;
        let parts = parts_of(places, keys, i);
        let same = |a: &[Value], b: &[Value]| {
            a.iter().zip(b).all(|(a, b)| {
                a == b || (!a.is_blank() && text::norm(&show(a)) == text::norm(&show(b)))
            })
        };
        let mut s = self.open(i)?;
        if let Some(p) = parts.iter().rfind(|p| same(&p.label, label)) {
            let mut flat = p.place.flat.clone();
            flat.table.body = p.body.clone();
            self.append(&flat, &mut s, &values(p.place, new), &|_| false)?;
            self.close(i, s);
            return Ok(());
        }
        let last = parts.last().ok_or("This list has no part to copy.")?;
        let t = &last.place.flat.table;
        let sheet = &self.book.sheets[i];
        let (c1, c2) = ends(t).ok_or("The list has no columns.")?;
        let used = |r: u32| used(sheet, r, c1, c2);
        let Shape {
            start,
            first,
            end,
            k,
            gap,
        } = self.shape(places, keys, &parts, parts.len() - 1).ok_or(
            "The label rows of this list are not where they were expected, so nothing was added.",
        )?;
        let block_end = end + k;
        let n = new.len() as u32;
        let size = (first - start) + n + k;
        let more = sheet.rows.iter().any(|r| r.r > block_end && used(r.r));
        let sh = Shift {
            sheet: self.head.sheets[i].0.clone(),
            columns: false,
            at: block_end + 1,
            n: if more { (gap + size) as i64 } else { 0 },
            grow: gap + size,
            first: parts[0].body[0].r,
            lo: 0,
            hi: 16_383,
        };
        self.shift(i, &mut s, &sh);
        let to = block_end + 1 + gap;
        let by = to as i64 - start as i64;
        // from the old part to the new one: the records have another number of rows
        let map = |r: u32| -> u32 {
            if r <= first {
                (r as i64 + by) as u32
            } else if r >= end && r <= block_end {
                (r as i64 + by) as u32 + n - 1 - (end - first)
            } else {
                r
            }
        };
        let moved = |f: &str| {
            formula::map_refs(f, |prefix, a, b| {
                let go = |mut e: formula::End| {
                    if let Some((r, fixed)) = e
                        .row
                        .filter(|r| prefix.is_empty() && r.0 >= start && r.0 <= block_end)
                    {
                        e.row = Some((map(r), fixed));
                    }
                    e
                };
                let mut z = b.map(go);
                if let (Some(b), Some(z)) = (b, &mut z) {
                    if b.row.is_some_and(|r| r.0 == end) && prefix.is_empty() {
                        z.row = b.row.map(|r| ((first as i64 + by) as u32 + n - 1, r.1));
                    }
                }
                Some((go(a), z))
            })
        };
        let old_rows: Vec<u32> = (start..first).chain(end + 1..=block_end).collect();
        for r in old_rows {
            let Some(row) = s.rows.get(&r).cloned() else {
                continue;
            };
            let q = if r < first {
                (r as i64 + by) as u32
            } else {
                (first as i64 + by) as u32 + n + (r - end - 1)
            };
            s.row(q).attrs = drop_hidden(&row.attrs);
            for (c, mut x) in row.cells {
                if x.has_formula() {
                    let f = sheet
                        .get(r, c)
                        .and_then(|x| x.formula.as_ref())
                        .map_or(String::new(), |f| f.to_string());
                    x = CellX {
                        attrs: style_attr(x.style().unwrap_or(0)),
                        inner: format!("<f>{}</f>", escape(&moved(&f))),
                    };
                }
                s.put(q, c, x);
            }
        }
        // the label itself
        let was = &last.label;
        let mut done = vec![false; was.len()];
        for r in start..first {
            for raw in sheet
                .index
                .get(&r)
                .iter()
                .flat_map(|k| &sheet.rows[**k].cells)
            {
                if let Some(v) = relabel(&raw.value, was, label, &last.place.flat.ctx, &mut done) {
                    let x = self.cell(&v, raw.style, None);
                    s.put((r as i64 + by) as u32, raw.c, x);
                }
            }
        }
        if (0..was.len()).any(|i| !done[i] && was[i] != label[i]) {
            return Err(
                "The line over a new part of this list could not be written, so nothing was added."
                    .into(),
            );
        }
        let merges: Vec<[u32; 4]> = s
            .merges()
            .into_iter()
            .filter(|m| m[0] >= start && m[2] < first)
            .map(|m| {
                [
                    (m[0] as i64 + by) as u32,
                    m[1],
                    (m[2] as i64 + by) as u32,
                    m[3],
                ]
            })
            .collect();
        s.add_merges(&merges);
        // the records, after the pattern of the last one
        let model = s.rows.get(&end).cloned().unwrap_or_default();
        let recent: Vec<u32> = parts
            .iter()
            .rev()
            .flat_map(|p| p.body.iter().rev())
            .take(30)
            .map(|l| l.r)
            .collect();
        let serial = serial_columns(
            sheet,
            &Table {
                body: last.body.clone(),
                ..t.clone()
            },
        );
        for (k, cells) in values(last.place, new).into_iter().enumerate() {
            let r = (first as i64 + by) as u32 + k as u32;
            s.row(r).attrs = drop_hidden(&model.attrs);
            for c in c1..=c2 {
                let style = model.cells.get(&c).and_then(|x| x.style()).unwrap_or(0);
                let v = cells
                    .iter()
                    .find(|v| v.0 == c)
                    .map(|v| v.1.clone())
                    .unwrap_or_default();
                if let Some((f, r0)) = column_formula(sheet, &recent, c) {
                    s.put(
                        r,
                        c,
                        CellX {
                            attrs: style_attr(style),
                            inner: format!(
                                "<f>{}</f>",
                                escape(&formula::shift(&f, r as i64 - r0 as i64, 0))
                            ),
                        },
                    );
                    if !v.is_blank() {
                        self.cached(&mut s, r, c, &v);
                    }
                    continue;
                }
                let v = if v.is_blank() && serial.contains(&c) {
                    Value::Int(k as i64 + 1)
                } else {
                    v
                };
                let sample = recent
                    .iter()
                    .filter_map(|q| sheet.get(*q, c))
                    .map(|x| &x.value)
                    .find(|v| !v.is_blank())
                    .cloned();
                if v.is_blank() && style == 0 {
                    continue;
                }
                let x = self.cell(&v, style, sample.as_ref());
                s.put(r, c, x);
            }
        }
        // a grand total that names the parts one by one: `D9+D17` gets `+D25`
        if k > 0 {
            let old_total = end + 1;
            let new_total = to + (first - start) + n;
            let from = to + size;
            let mut fixed = vec![];
            for (r, row) in s.rows.range(from..) {
                for (c, x) in &row.cells {
                    let Some(f) = formula_of(&x.inner) else {
                        continue;
                    };
                    let own = formula::a1(old_total, *c);
                    let names = formula::parts(&f.text).iter().any(|p| matches!(p, formula::Part::Ref("", a, None) if a.row.map(|r| r.0) == Some(old_total) && a.col.map(|v| v.0) == Some(*c)));
                    if names && f.text.ends_with(&own) && !f.text.contains(['*', '/', '(']) {
                        fixed.push((
                            *r,
                            *c,
                            format!(
                                "{}<f>{}+{}</f>",
                                &x.inner[..f.at.0],
                                escape(&f.text),
                                formula::a1(new_total, *c)
                            ),
                        ));
                    }
                }
            }
            for (r, c, inner) in fixed {
                if let Some(x) = s.row(r).cells.get_mut(&c) {
                    x.inner = inner;
                }
                s.touched.insert((r, c), false);
            }
        }
        self.close(i, s);
        Ok(())
    }

    /// Adds rows at the end of a list. `blank` names columns whose values are not copied nor filled.
    /// Returns the row numbers used.
    fn append(
        &mut self,
        flat: &Flat,
        s: &mut SheetX,
        rows: &[Vec<(u32, Value)>],
        blank: &dyn Fn(u32) -> bool,
    ) -> Result<Vec<u32>, String> {
        let t = &flat.table;
        let i = flat.sheet;
        let sheet = &self.book.sheets[i];
        let (c1, c2) = ends(t).ok_or("The list has no columns.")?;
        let bottom = t.head.map(|h| h.1);
        let first = t
            .body
            .first()
            .map(|l| l.r)
            .or(bottom.map(|b| b + 1))
            .unwrap_or(0);
        let last = t.body.last().map(|l| l.r);
        let model = last.unwrap_or(first);
        let from = last.map_or(first, |l| l + 1);
        let mut serial: Vec<u32> = self.serial.keys().copied().collect();
        if !t.body.is_empty() {
            serial.extend(serial_columns(sheet, t));
        }
        // lines below that are ready to be filled: only formulas, numbers of the row, or just borders
        let mut free = 0u32;
        let mut stop = None;
        let mut empty_run = 0u32;
        for r in from..from + 5000 {
            let row = sheet.index.get(&r).map(|k| &sheet.rows[*k]);
            let cells: Vec<_> = row
                .iter()
                .flat_map(|x| &x.cells)
                .filter(|x| x.c >= c1 && x.c <= c2 && (!x.value.is_blank() || x.formula.is_some()))
                .collect();
            if cells.is_empty() {
                empty_run += 1;
                if sheet.rows.last().is_none_or(|l| l.r < r) {
                    break;
                }
                continue;
            }
            let ready = !t.totals.contains(&r)
                && cells.iter().all(|x| serial.contains(&x.c) || (x.formula.is_some() && matches!(&x.value, v if v.is_blank() || v.as_f64() == Some(0.0) || matches!(v, Value::Text(t) if text::nothing(t)))));
            if ready && empty_run == 0 {
                free += 1;
            } else {
                stop = Some(r);
                break;
            }
        }
        let need = rows.len() as u32;
        if stop.is_some() {
            // a drawn but empty form in front of the total
            if empty_run >= 3 {
                free += empty_run - 1;
            } else if t.body.is_empty() && free == 0 && empty_run > 0 {
                // the one row that a new sheet keeps for its first record
                free = 1;
            }
            if need > free {
                let sh = Shift {
                    sheet: self.head.sheets[i].0.clone(),
                    columns: false,
                    at: from + free,
                    n: (need - free) as i64,
                    grow: need - free,
                    first,
                    lo: 0,
                    hi: 16_383,
                };
                let sh = self.beside(flat, sh, c1, c2);
                self.shift(i, s, &sh);
            }
        }
        // ranges that end on the last row reach over the new ones
        // on a new sheet they still have its one row
        let kept = u32::from(t.body.is_empty());
        if need > kept && !(stop.is_some() && free <= kept) {
            let sh = Shift {
                sheet: self.head.sheets[i].0.clone(),
                columns: false,
                at: from + kept,
                n: 0,
                grow: need - kept,
                first,
                lo: c1,
                hi: c2,
            };
            self.shift(i, s, &sh);
        }
        let model_row = s.rows.get(&model).cloned().unwrap_or_default();
        let mut recent: Vec<u32> = t.body.iter().rev().take(30).map(|l| l.r).collect();
        if !self.recent.is_empty() {
            recent = std::mem::take(&mut self.recent);
        }
        let mut used = vec![];
        for (k, values) in rows.iter().enumerate() {
            let r = from + k as u32;
            used.push(r);
            let is_new = s
                .rows
                .get(&r)
                .is_none_or(|x| x.attrs.is_empty() && x.cells.is_empty());
            if is_new && r != model {
                s.row(r).attrs = drop_hidden(&model_row.attrs);
            } else {
                let shown = drop_hidden(&s.row(r).attrs);
                s.row(r).attrs = shown;
            }
            for c in c1..=c2 {
                let value = values
                    .iter()
                    .find(|v| v.0 == c)
                    .map(|v| v.1.clone())
                    .unwrap_or_default();
                let have = s.cell(r, c).cloned();
                let look = have
                    .as_ref()
                    .and_then(|x| x.style())
                    .or(model_row.cells.get(&c).and_then(|x| x.style()))
                    .or_else(|| recent.iter().find_map(|q| s.cell(*q, c)?.style()));
                let look = look.unwrap_or(0);
                // the formula of the column
                if have.as_ref().is_some_and(|x| x.has_formula()) {
                    if !blank(c) && !value.is_blank() {
                        self.cached(s, r, c, &value);
                    }
                    continue;
                }
                if blank(c) {
                    let keep = column_formula(sheet, &recent, c)
                        .or_else(|| ready(sheet, first, c, t.body.is_empty()));
                    let day = flat.cross.as_ref().is_some_and(|x| {
                        x.days
                            .iter()
                            .flat_map(|b| b.cols.iter().flatten())
                            .any(|j| t.cols[*j].c == c)
                    });
                    let keep = keep.filter(|f| !day || !risky(&f.0));
                    let x = match keep {
                        Some((f, r0)) => CellX {
                            attrs: style_attr(look),
                            inner: format!(
                                "<f>{}</f>",
                                escape(&formula::shift(&f, r as i64 - r0 as i64, 0))
                            ),
                        },
                        None => CellX {
                            attrs: style_attr(look),
                            inner: String::new(),
                        },
                    };
                    s.put(r, c, x);
                    continue;
                }
                // the first row of a new sheet has a formula of its own when it starts a balance
                let like = self
                    .like
                    .as_ref()
                    .filter(|_| t.body.is_empty() && r != first);
                let like = like.and_then(|(j, rows)| {
                    let x = column_formula(&self.book.sheets[*j], rows, c)?;
                    (!x.0.contains('!')).then_some(x)
                });
                let waits = || ready(sheet, first, c, t.body.is_empty());
                if let Some((f, r0)) = column_formula(sheet, &recent, c)
                    .or_else(|| waits().and(like))
                    .or_else(waits)
                {
                    let f = formula::shift(&f, r as i64 - r0 as i64, 0);
                    s.put(
                        r,
                        c,
                        CellX {
                            attrs: style_attr(look),
                            inner: format!("<f>{}</f>", escape(&f)),
                        },
                    );
                    if !value.is_blank() {
                        self.cached(s, r, c, &value);
                    }
                    continue;
                }
                let value = if value.is_blank() && serial.contains(&c) {
                    let before = (0..k as u32 + 1).find_map(|b| {
                        let q = r.checked_sub(b + 1)?;
                        number_in(s, q, c)
                            .map(|n| n + b as f64 + 1.0)
                            .filter(|_| q >= first)
                    });
                    if have.as_ref().is_some_and(|x| !x.is_empty()) {
                        continue;
                    }
                    Value::Int(before.or(self.serial.get(&c).copied()).unwrap_or(1.0) as i64)
                } else {
                    value
                };
                if value.is_blank() && have.is_some() {
                    continue;
                }
                if let Some(mark) = self.again.get(&c).filter(|_| !value.is_blank()) {
                    let above = match k.checked_sub(1) {
                        Some(q) => rows[q].iter().find(|v| v.0 == c).map(|v| v.1.clone()),
                        // blank below its first row: the last one written holds
                        None => t.body.iter().rev().find_map(|l| {
                            let v = &sheet.get(l.r, c)?.value;
                            (!v.is_blank()).then(|| v.clone())
                        }),
                    };
                    let same = above.is_some_and(|v| match (&v, &value) {
                        (Value::Text(t), Value::Date(_)) => {
                            text::full_date(t, false).is_some_and(|d| d == value)
                        }
                        (a, b) => a == b,
                    });
                    if same {
                        let v = match mark.is_empty() {
                            true => Value::Null,
                            false => Value::text(mark.as_str()),
                        };
                        let x = self.cell(&v, look, None);
                        s.put(r, c, x);
                        continue;
                    }
                }
                let sample = recent
                    .iter()
                    .filter_map(|q| sheet.get(*q, c))
                    .map(|x| &x.value)
                    .find(|v| !v.is_blank())
                    .cloned()
                    .or_else(|| self.samples.get(&c).cloned());
                let x = self.cell(&value, look, sample.as_ref());
                s.put(r, c, x);
            }
        }
        Ok(used)
    }
    /// When another list stands beside this one, only the cells under this list move.
    fn beside(&self, flat: &Flat, mut sh: Shift, c1: u32, c2: u32) -> Shift {
        let g = crate::detect::Grid::new(self.book, &self.book.sheets[flat.sheet]);
        let other = crate::detect::tables(&g).iter().any(|t| {
            let Some((a, b)) = ends(t) else { return false };
            let end = t.last_seen.max(t.body.last().map_or(0, |l| l.r));
            (b < c1 || a > c2) && end >= sh.at
        });
        let crossed = g
            .sheet
            .merges
            .iter()
            .any(|m| m[2] >= sh.at && (m[1] < c1 && m[3] >= c1 || m[1] <= c2 && m[3] > c2));
        if other && !crossed {
            sh.lo = c1;
            sh.hi = c2;
        }
        sh
    }
    /// Puts the result of a formula in, until Excel works it out again.
    fn cached(&mut self, s: &mut SheetX, r: u32, c: u32, v: &Value) {
        let from1904 = self.head.from1904;
        let Some(x) = s.row(r).cells.get_mut(&c) else {
            return;
        };
        let Some(f) = formula_of(&x.inner) else {
            return;
        };
        let (kind, text) = match v {
            Value::Text(t) => (" t=\"str\"", escape(t)),
            Value::Bool(b) => (" t=\"b\"", (*b as u8).to_string()),
            v => match plain(v, from1904) {
                Some(n) => ("", n),
                None => return,
            },
        };
        let style = x.style().unwrap_or(0);
        x.attrs = style_attr(style) + kind;
        x.inner = format!("{}<v>{text}</v>", &x.inner[f.at.0..f.at.1]);
        s.touched.insert((r, c), true);
    }
    /// A value as a cell, written the way the column writes it.
    fn cell(&mut self, v: &Value, style: u32, sample: Option<&Value>) -> CellX {
        let format = self
            .book
            .styles
            .get(style as usize)
            .map_or(Format::General, |s| s.format);
        let mut style = style;
        let v = match (v, sample) {
            (Value::Date(d), Some(Value::Text(t))) => {
                text_date(t, *d).map_or(v.clone(), Value::text)
            }
            (Value::Date(d), Some(Value::Int(n)))
                if (1..=31).contains(n) && !matches!(format, Format::Date | Format::DateTime) =>
            {
                Value::Int(d.day() as i64)
            }
            (Value::Int(_) | Value::Num(_), Some(Value::Text(t)))
                if format == Format::Text && text::number(t).is_some() =>
            {
                Value::text(show(v))
            }
            (Value::Text(t), _) if format == Format::Time => match clock(t) {
                Some(n) => Value::Num(n),
                None => v.clone(),
            },
            _ => v.clone(),
        };
        if matches!(v, Value::Date(_) | Value::DateTime(_))
            && !matches!(format, Format::Date | Format::DateTime)
        {
            style = self.date_style(style, matches!(v, Value::DateTime(_)));
        }
        let attrs = style_attr(style);
        match &v {
            v if v.is_blank() => CellX {
                attrs,
                inner: String::new(),
            },
            Value::Text(t) => CellX {
                attrs: attrs + " t=\"inlineStr\"",
                inner: format!("<is><t xml:space=\"preserve\">{}</t></is>", escape(t)),
            },
            Value::Bool(b) => CellX {
                attrs: attrs + " t=\"b\"",
                inner: format!("<v>{}</v>", *b as u8),
            },
            v => CellX {
                attrs,
                inner: plain(v, self.head.from1904)
                    .map_or(String::new(), |n| format!("<v>{n}</v>")),
            },
        }
    }
    /// The same look, showing a date.
    fn date_style(&mut self, style: u32, time: bool) -> u32 {
        let wb = self.head.part.clone();
        let Some(part) = self
            .pack
            .rels(&wb)
            .into_iter()
            .find(|r| r.kind == "styles")
            .map(|r| r.target)
        else {
            return style;
        };
        let Some(x) = self.pack.get(&part) else {
            return style;
        };
        let format = if time { "22" } else { "14" };
        let mut inside = false;
        let mut n = 0u32;
        let mut tag: Option<(usize, usize)> = None;
        let mut found: Vec<String> = vec![];
        let mut open: Option<(usize, usize)> = None;
        let mut end = None;
        let mut scan = Scan::new(&x);
        let mut body_end = 0;
        while let Some(t) = scan.next() {
            match (t.kind, t.name) {
                (Kind::Open, "cellXfs") => {
                    inside = true;
                    open = Some((t.start, t.end));
                }
                (Kind::Close, "cellXfs") => {
                    end = Some(t.start);
                    break;
                }
                (Kind::Open | Kind::Empty, "xf") if inside => {
                    let whole = if t.kind == Kind::Empty {
                        t.end
                    } else {
                        scan.by_ref()
                            .find(|c| c.name == "xf" && c.kind == Kind::Close)
                            .map_or(t.end, |c| c.end)
                    };
                    found.push(x[t.start..whole].to_string());
                    if n == style {
                        tag = Some((t.start, t.end));
                        body_end = whole;
                    }
                    n += 1;
                }
                _ => {}
            }
        }
        let (Some((a, b)), Some(end), Some(open)) = (tag, end, open) else {
            return style;
        };
        let new = with_attr(
            &with_attr(&x[a..b], "numFmtId", Some(format)),
            "applyNumberFormat",
            Some("1"),
        ) + &x[b..body_end];
        if let Some(i) = found.iter().position(|f| *f == new) {
            return i as u32;
        }
        let list = with_attr(&x[open.0..open.1], "count", Some(&(n + 1).to_string()));
        self.pack.set(
            &part,
            format!(
                "{}{list}{}{new}{}",
                &x[..open.0],
                &x[open.1..end],
                &x[end..]
            ),
        );
        n
    }

    // ------------------------------------------------------------ days across
    /// Fills a cross list. `true` when a day was added first and the step must be taken again.
    fn cross(&mut self, p: &Place, new: &[&Record]) -> Result<bool, String> {
        let flat = p.flat;
        let i = flat.sheet;
        let Some(x) = &flat.cross else {
            return Ok(false);
        };
        let sheet = &self.book.sheets[i];
        let n = x.entity.len();
        let key_field = p
            .fields
            .iter()
            .position(|f| *f == Some(n))
            .ok_or("The day of the new rows is missing.")?;
        let key = |r: &Record| -> Value {
            r.cells
                .get(key_field)
                .map(|c| c.value.as_date().map_or(c.value.clone(), Value::Date))
                .unwrap_or_default()
        };
        let block = |k: &Value| {
            x.days
                .iter()
                .find(|b| b.key == *k || text::norm(&show(&b.key)) == text::norm(&show(k)))
        };
        let mut s = self.open(i)?;
        // days without columns
        let mut missing: Vec<NaiveDate> = new
            .iter()
            .filter(|r| block(&key(r)).is_none())
            .filter_map(|r| key(r).as_date())
            .collect();
        missing.sort_unstable();
        missing.dedup();
        if let Some(day) = missing.first() {
            self.add_day(flat, &mut s, *day)?;
            self.close(i, s);
            return Ok(true);
        }
        if new.iter().any(|r| block(&key(r)).is_none()) {
            return Err("A new row names a group that has no columns in this list.".into());
        }
        // entities
        let field_of = |j: usize| p.fields.iter().position(|f| *f == Some(j));
        let who = identity_or_all(&crate::detect::Grid::new(self.book, sheet), &flat.table, x);
        let mut rows: BTreeMap<Vec<String>, u32> = BTreeMap::new();
        let g = crate::detect::Grid::new(self.book, sheet);
        for l in &flat.table.body {
            let k: Vec<String> = who
                .iter()
                .map(|k| plain_text(&g, l.r, flat.table.cols[x.entity[*k]].c))
                .collect();
            rows.entry(k).or_insert(l.r);
        }
        let name_of = |r: &Record| -> Vec<String> {
            who.iter()
                .map(|k| {
                    field_of(*k)
                        .and_then(|i| r.cells.get(i))
                        .map_or(String::new(), |c| text::norm(&show(&c.value)))
                })
                .collect()
        };
        let mut added: Vec<(Vec<String>, Vec<(u32, Value)>)> = vec![];
        for r in new {
            let k = name_of(r);
            if rows.contains_key(&k) || added.iter().any(|a| a.0 == k) {
                continue;
            }
            let cells = (0..n)
                .filter_map(|j| {
                    Some((
                        flat.table.cols[x.entity[j]].c,
                        r.cells.get(field_of(j)?)?.value.clone(),
                    ))
                })
                .collect();
            added.push((k, cells));
        }
        if !added.is_empty() {
            let own: Vec<u32> = x.entity.iter().map(|e| flat.table.cols[*e].c).collect();
            let list: Vec<Vec<(u32, Value)>> = added.iter().map(|a| a.1.clone()).collect();
            let at = self.append(flat, &mut s, &list, &|c| !own.contains(&c))?;
            for (a, r) in added.into_iter().zip(at) {
                rows.insert(a.0, r);
            }
        }
        // the cells of the day
        let samples: Vec<u32> = flat.table.body.iter().map(|l| l.r).take(60).collect();
        for r in new {
            let Some(b) = block(&key(r)) else { continue };
            let Some(row) = rows.get(&name_of(r)).copied() else {
                continue;
            };
            let lost = |m: usize| {
                let v = field_of(n + 1 + m).and_then(|i| r.cells.get(i));
                b.cols[m].is_none() && v.is_some_and(|v| !v.value.is_blank())
            };
            if (0..b.cols.len()).any(lost) {
                return Err("A new row has a value for which its day has no column.".into());
            }
            for (m, col) in b.cols.iter().enumerate() {
                let (Some(col), Some(v)) = (col, field_of(n + 1 + m).and_then(|i| r.cells.get(i)))
                else {
                    continue;
                };
                let c = flat.table.cols[*col].c;
                let have = s.cell(row, c).cloned();
                let form = self.forms.get(m).cloned().flatten();
                if let (Some((f, r0, c0)), true) =
                    (form, have.as_ref().is_none_or(|x| x.is_empty()))
                {
                    let f = formula::shift(&f, row as i64 - r0 as i64, c as i64 - c0 as i64);
                    let style = have.as_ref().and_then(|x| x.style()).unwrap_or(0);
                    s.put(
                        row,
                        c,
                        CellX {
                            attrs: style_attr(style),
                            inner: format!("<f>{}</f>", escape(&f)),
                        },
                    );
                    self.cached(&mut s, row, c, &v.value);
                    continue;
                }
                if v.value.is_blank() {
                    continue;
                }
                if have.as_ref().is_some_and(|x| x.has_formula()) {
                    self.cached(&mut s, row, c, &v.value);
                    continue;
                }
                if have.as_ref().is_some_and(|x| !x.is_empty()) && !self.options.overwrite {
                    continue;
                }
                let style = have
                    .as_ref()
                    .and_then(|x| x.style())
                    .or_else(|| s.cell(samples.first().copied()?, c)?.style())
                    .unwrap_or(0);
                let sample = samples
                    .iter()
                    .filter_map(|q| sheet.get(*q, c))
                    .map(|x| &x.value)
                    .find(|v| !v.is_blank())
                    .cloned();
                let new = self.cell(&v.value, style, sample.as_ref());
                s.put(row, c, new);
            }
        }
        self.close(i, s);
        Ok(false)
    }

    /// Adds the columns of one day behind the nearest earlier day.
    fn add_day(&mut self, flat: &Flat, s: &mut SheetX, day: NaiveDate) -> Result<(), String> {
        let none = "This list has no days across.";
        let x = flat.cross.as_ref().ok_or(none)?;
        let before = x
            .days
            .iter()
            .rposition(|b| b.key.as_date().is_some_and(|d| d < day));
        let near = before.unwrap_or(0);
        let old = x.days.get(near).and_then(|b| b.key.as_date()).ok_or(none)?;
        let runs = runs(flat)
            .ok_or("The columns of one day do not stand together, so a new day cannot be added.")?;
        if !x.months
            && (old.year(), old.month()) != (day.year(), day.month())
            && !self.says_month(flat, &runs[0][near], old)
        {
            return Err(format!(
                "The headings of this list show only day numbers, so {} has no place in it.",
                day.format("%d/%m/%Y")
            ));
        }
        for run in &runs {
            let (a, width) = run[near];
            let at = if before.is_some() { a + width } else { a };
            let first = run.iter().map(|r| r.0).min().unwrap_or(a);
            self.insert_block(flat, s, flat.sheet, (a, a + width - 1), at, first)?;
            let now = if at <= a { a + width } else { a };
            self.date_headings(flat, s, a, (now, width), at, old, day);
        }
        Ok(())
    }
    /// Whether the headings over one day say its month too.
    fn says_month(&self, flat: &Flat, block: &(u32, u32), old: NaiveDate) -> bool {
        let Some((top, bottom)) = flat.table.head else {
            return false;
        };
        let Some(other) = old
            .with_day(1)
            .and_then(|d| d.checked_add_months(chrono::Months::new(1)))
            .and_then(|d| d.with_day(old.day().min(28)))
        else {
            return false;
        };
        let sheet = &self.book.sheets[flat.sheet];
        (top..=bottom).any(|r| {
            (block.0..block.0 + block.1)
                .filter_map(|c| sheet.get(r, c))
                .any(|x| match &x.value {
                    Value::Date(d) => *d == old,
                    Value::DateTime(t) => t.date() == old,
                    Value::Text(t) => {
                        readings(t)
                            .iter()
                            .any(|w| w.d == Some(old.day()) && w.m == Some(old.month()))
                            && rename(t, old, other, Period::Day, false).is_some()
                    }
                    _ => false,
                })
        })
    }
    /// Copies a block of columns to a new place, with looks, headings, formulas and widths, without values.
    fn insert_block(
        &mut self,
        flat: &Flat,
        s: &mut SheetX,
        i: usize,
        block: (u32, u32),
        at: u32,
        first: u32,
    ) -> Result<(), String> {
        let (a, b) = block;
        let width = b - a + 1;
        let top = flat.table.head.map_or(0, |h| h.0);
        let sh = Shift {
            sheet: self.head.sheets[i].0.clone(),
            columns: true,
            at,
            n: width as i64,
            grow: width,
            first,
            lo: 0,
            hi: 1_048_575,
        };
        self.shift(i, s, &sh);
        let a = if at <= a { a + width } else { a };
        let by = at as i64 - a as i64;
        let head = flat.table.head.map_or(0, |h| h.1);
        let mut new = vec![];
        for (r, row) in &s.rows {
            for (c, x) in row.cells.range(a..a + width) {
                let to = (*c as i64 + by) as u32;
                let mut y = x.clone();
                if let Some(f) = formula_of(&x.inner) {
                    let text = if f.text.is_empty() {
                        self.book.sheets[i]
                            .get(*r, *c)
                            .and_then(|x| x.formula.as_ref())
                            .map_or(String::new(), |f| f.to_string())
                    } else {
                        f.text
                    };
                    y.inner = format!("<f>{}</f>", escape(&formula::shift(&text, 0, by)));
                    y.attrs = style_attr(x.style().unwrap_or(0));
                    if *r > head && risky(&text) && flat.table.body.iter().any(|l| l.r == *r) {
                        y.inner = String::new();
                    }
                } else if *r > head || *r < top {
                    y.inner = String::new();
                    y.attrs = style_attr(x.style().unwrap_or(0));
                }
                new.push((*r, to, y));
            }
        }
        for (r, c, x) in new {
            s.put(r, c, x);
        }
        // a total that names the days one by one, `D5+H5+L5`, names the new one too
        let mut named = vec![];
        for (r, row) in &s.rows {
            for (c, x) in &row.cells {
                if (a..a + width).contains(c) || (at..at + width).contains(c) {
                    continue;
                }
                let Some(f) = formula_of(&x.inner).filter(|f| !f.text.is_empty()) else {
                    continue;
                };
                if let Some(text) = one_more(&f.text, (a, a + width - 1), width, by) {
                    named.push((*r, *c, x.inner.clone(), f.at, text));
                }
            }
        }
        for (r, c, inner, f, text) in named {
            if let Some(x) = s.row(r).cells.get_mut(&c) {
                x.inner = format!("{}<f>{}</f>{}", &inner[..f.0], escape(&text), &inner[f.1..]);
            }
            s.touched.insert((r, c), false);
        }
        s.copy_widths(a, at, width);
        let merges: Vec<[u32; 4]> = s
            .merges()
            .into_iter()
            .filter(|m| m[1] >= a && m[3] < a + width)
            .map(|m| {
                [
                    m[0],
                    (m[1] as i64 + by) as u32,
                    m[2],
                    (m[3] as i64 + by) as u32,
                ]
            })
            .collect();
        s.add_merges(&merges);
        // a heading over all the days reaches over the new one too
        if at > a {
            s.widen_merges(at, a, width, head);
        }
        Ok(())
    }
    /// Writes the new day over the block at `at`, in the way the block of `old` at `source` (as the book was read, now
    /// at `from`) writes its own.
    #[allow(clippy::too_many_arguments)]
    fn date_headings(
        &mut self,
        flat: &Flat,
        s: &mut SheetX,
        source: u32,
        from: (u32, u32),
        at: u32,
        old: NaiveDate,
        day: NaiveDate,
    ) -> bool {
        let i = flat.sheet;
        let Some((top, bottom)) = flat.table.head else {
            return true;
        };
        // what the heading says, when that is another day than it stands for
        let was = flat.cross.as_ref().and_then(|c| {
            let b = c.days.iter().find(|b| b.key == Value::Date(old))?;
            b.was
        });
        let mut hit = false;
        let months = flat.cross.as_ref().is_some_and(|c| c.months);
        let sheet = &self.book.sheets[i];
        for r in top.saturating_sub(2)..=bottom {
            for k in 0..from.1 {
                let Some(raw) = sheet.get(r, source + k).filter(|x| !x.value.is_blank()) else {
                    continue;
                };
                let new = was
                    .and_then(|w| new_day(&raw.value, w, day, months))
                    .or_else(|| new_day(&raw.value, old, day, months));
                let Some(new) = new else {
                    continue;
                };
                hit |= short_day(&show(&raw.value), old, day).is_none();
                let to = at + k;
                if raw.formula.is_some() && s.cell(r, to).is_some_and(|x| x.has_formula()) {
                    self.cached(s, r, to, &new);
                    continue;
                }
                let style = s
                    .cell(r, to)
                    .and_then(|x| x.style())
                    .or(s.cell(r, from.0 + k).and_then(|x| x.style()))
                    .unwrap_or(raw.style);
                let x = self.cell(&new, style, None);
                s.put(r, to, x);
            }
        }
        hit
    }

    // ------------------------------------------------------------ new sheets
    /// Adds a sheet for a new period: a copy of the latest one, without its records.
    #[allow(clippy::too_many_arguments)]
    fn new_sheet(
        &mut self,
        places: &[Place],
        family: &Family,
        kind: Period,
        day: NaiveDate,
        days: &[NaiveDate],
        label: &Option<(Vec<usize>, Vec<Value>)>,
        fits: &[bool],
        new: &[&Record],
    ) -> Result<(String, usize, Flat, Vec<(usize, Flat)>), String> {
        let order = |f: &Flat| -> (i32, u32, u32) {
            let c = &f.ctx;
            let y = c.m.and_then(|m| c.year_of(m)).or(c.y).unwrap_or(0);
            (y, c.m.or(c.week).unwrap_or(0), c.d.unwrap_or(0))
        };
        let source = places
            .iter()
            .zip(fits)
            .filter(|p| *p.1)
            .map(|p| p.0.flat)
            .max_by_key(|f| order(f))
            .ok_or("There is no sheet to copy.")?;
        let i = source.sheet;
        // a list cut into blocks: the first block is the pattern, the others go
        let parts = label
            .as_ref()
            .map_or(vec![], |(keys, _)| parts_of(places, keys, i));
        let source = parts.first().map_or(source, |p| p.place.flat);
        let old = match kind {
            Period::Day => source.ctx.day(),
            Period::Week => source
                .ctx
                .day()
                .or_else(|| crate::cross::week_start(source.ctx.y?, source.ctx.week?)),
            _ => source
                .ctx
                .year_of(source.ctx.m.unwrap_or(1))
                .and_then(|y| NaiveDate::from_ymd_opt(y, source.ctx.m.unwrap_or(1), 1)),
        }
        .ok_or("The period of the last sheet is not known, so no new one was made.")?;
        let day = match kind {
            Period::Month => {
                // a sheet for two months at a time
                let until = source.period.as_ref().and_then(|p| p.1.until);
                let n = until.map_or(1, |u| (u + 12 - old.month()) % 12 + 1) as i32;
                let far = (day.year() - old.year()) * 12 + day.month() as i32 - old.month() as i32;
                let far = far.div_euclid(n) * n;
                let to = old.year() * 12 + old.month0() as i32 + far;
                NaiveDate::from_ymd_opt(to.div_euclid(12), to.rem_euclid(12) as u32 + 1, 1)
                    .unwrap_or(day)
            }
            Period::Year => NaiveDate::from_ymd_opt(day.year(), old.month(), 1).unwrap_or(day),
            Period::Week => old + Duration::days((day - old).num_days().div_euclid(7) * 7),
            Period::Day => day,
        };
        let old_name = self.head.sheets[i].0.clone();
        let long = family.parts.iter().any(|p| {
            let n = self.head.sheets[p.0.sheet].0.to_lowercase();
            text::MONTHS.iter().any(|m| m.len() > 4 && n.contains(m)) && p.0.sheet != i
        });
        let name = rename(&old_name, old, day, kind, long)
            .filter(|n| !self.head.sheets.iter().any(|s| s.0.eq_ignore_ascii_case(n)))
            .ok_or(format!(
                "No name could be made for the sheet after {old_name}."
            ))?;
        // copy
        let from = self.sheet_part(i);
        let dir = from
            .rsplit_once('/')
            .map_or("xl/worksheets", |d| d.0)
            .to_string();
        let to = self.pack.free(&format!("{dir}/sheet"), ".xml");
        let text = self
            .pack
            .get(&from)
            .ok_or("A sheet of the workbook could not be read.")?;
        let mut s = SheetX::parse(&text).ok_or("A sheet of the workbook could not be read.")?;
        s.head = with_no(&s.head, "tabSelected");
        self.copy_relations(&from, &to, &mut s, &old_name, &name);
        // the sheet before the old one becomes the old one: opening balances
        let before = places
            .iter()
            .map(|p| p.flat)
            .filter(|f| f.sheet != i && order(f) < order(source))
            .max_by_key(|f| order(f));
        let end = |f: &Flat| f.table.body.last().map_or(0, |l| l.r);
        let roll = before.map(|f| (self.head.sheets[f.sheet].0.clone(), end(f), end(source)));
        for row in s.rows.clone() {
            for (c, x) in row.1.cells {
                let Some(f) = formula_of(&x.inner).filter(|f| f.text.contains('!')) else {
                    continue;
                };
                let new = roll_refs(&f.text, &old_name, &name, roll.as_ref());
                if new != f.text {
                    let inner = format!(
                        "{}{}{}</f>{}",
                        &x.inner[..f.at.0],
                        f.tag,
                        escape(&new),
                        &x.inner[f.at.1..]
                    );
                    if let Some(x) = s.row(row.0).cells.get_mut(&c) {
                        x.inner = inner;
                    }
                }
            }
        }
        self.pack.set(&to, s.text());
        self.touched.new.insert(to.clone());
        self.touched.copied.push(crate::dress::Copied {
            part: to.clone(),
            from: old_name.clone(),
            old,
            new: day,
            kind,
        });
        self.pack.add_content_type(
            &to,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml",
        );
        let up = places
            .iter()
            .map(|p| p.flat)
            .filter(|f| f.sheet != i)
            .all(|f| (order(f) < order(source)) == (f.sheet < i));
        let pos = if up || places.len() < 2 { i + 1 } else { i };
        self.register(&to, &old_name, &name, i, pos)?;
        self.head
            .sheets
            .insert(pos, (name.clone(), to.clone(), false));

        // empty the lists of the copy, the lowest first
        let sheet = &self.book.sheets[i];
        let g = crate::detect::Grid::new(self.book, sheet);
        let mut tables = crate::detect::tables(&g);
        tables.sort_by_key(|t| std::cmp::Reverse(t.body.first().map_or(0, |l| l.r)));
        let crossed = source.cross.as_ref();
        let mut flat = source.clone();
        flat.sheet = pos;
        // further blocks with names across
        let group = |f: &Flat| f.sheet == i && f.cross.as_ref().is_some_and(|c| c.name == "Group");
        let mut others: Vec<(usize, Flat)> = (0..places.len())
            .map(|k| (k, places[k].flat))
            .filter(|(_, f)| group(source) && group(f) && !std::ptr::eq(*f, source))
            .map(|(k, f)| (k, f.clone()))
            .collect();
        others.iter_mut().for_each(|o| o.1.sheet = pos);
        // a list with several totals keeps the first
        let at = places.iter().position(|p| std::ptr::eq(p.flat, source));
        let turns = at
            .and_then(|k| Some((turns::turns(self.book, places, k)?, &places[k])))
            .filter(|(t, _)| t.parts.len() > 1);
        let first = turns
            .as_ref()
            .and_then(|(t, p)| new.iter().filter_map(|r| t.start(p, r)).min());
        let turns = turns.map(|t| t.0);
        let mut cut_done = false;
        let mut wide = vec![];
        for t in &tables {
            let own = t.head == source.table.head && ends(t) == ends(&source.table);
            if let (true, Some(turns)) = (own && label.is_none(), &turns) {
                self.first_turn(i, turns, first, &tables, &mut s, pos, &mut flat)?;
                continue;
            }
            let part = |p: &Part| p.place.flat.table.head == t.head;
            if let (Some((keys, label)), true) = (label, parts.iter().any(part)) {
                if !std::mem::replace(&mut cut_done, true) {
                    self.first_block(places, keys, &parts, label, &tables, &mut s, pos, &mut flat)?;
                }
                continue;
            }
            if own && crossed.is_some_and(|c| c.name != "Group") {
                self.empty_days(source, &mut s);
                continue;
            }
            if !own && crate::detect::days_from(&t.cols).is_some() {
                return Err("The sheet to copy holds several lists with days across, so no new sheet was made. Add the sheet by hand first.".into());
            }
            let gone = self.empty_list(t, &tables, &mut s, pos);
            if own {
                flat.table.body.clear();
            }
            for (_, o) in &mut others {
                if o.table.head == t.head && ends(&o.table) == ends(t) {
                    o.table.body.clear();
                }
            }
            match gone {
                Some(g) => {
                    g.follow(&mut flat.table);
                    others.iter_mut().for_each(|o| g.follow(&mut o.1.table));
                }
                None => wide.push(t),
            }
        }
        for t in wide {
            if let Some(g) = self.empty_rows(t, &mut s, pos) {
                g.follow(&mut flat.table);
                others.iter_mut().for_each(|o| g.follow(&mut o.1.table));
            }
        }
        // titles and lone dates above the lists
        let top = tables
            .iter()
            .filter_map(|t| t.head)
            .map(|h| h.0)
            .min()
            .unwrap_or(0);
        for row in sheet.rows.iter().take_while(|r| r.r < top) {
            for raw in &row.cells {
                if raw.formula.is_some() {
                    continue;
                }
                let mine = label.is_some() && flat.table.last_seen == row.r;
                // `May` is short and long: the titles of the other sheets say which
                let full = long || long_month(self.book, places, row.r, raw.c);
                if let Some(v) = title_for(&raw.value, old, day, kind, full).filter(|_| !mine) {
                    let x = self.cell(&v, raw.style, None);
                    s.put(row.r, raw.c, x);
                }
            }
        }
        if let Some(c) = crossed.filter(|c| c.name != "Group" && kind != Period::Day) {
            self.new_days(source, c, &mut s, pos, old, day, days, &mut flat)?;
        }
        self.close(pos, s);
        let k = places
            .iter()
            .position(|p| std::ptr::eq(p.flat, source))
            .unwrap_or(0);
        let within = |t: &Table| {
            let last = t.body.last().map_or(0, |l| l.r);
            t.totals.iter().any(|r| *r < last)
        };
        if within(&source.table) && flat.table.totals.is_empty() && source.cross.is_none() {
            self.touched.notes.push(format!(
                "{name}: the subtotals inside the list follow no month, week or day, so the new sheet has none."
            ));
        }
        Ok((name, k, flat, others))
    }
    /// Leaves only the first block of a copied sheet, empty and under its new line.
    #[allow(clippy::too_many_arguments)]
    fn first_block(
        &mut self,
        places: &[Place],
        keys: &[usize],
        parts: &[Part],
        label: &[Value],
        tables: &[Table],
        s: &mut SheetX,
        pos: usize,
        flat: &mut Flat,
    ) -> Result<(), String> {
        const NO: &str = "The blocks of the sheet to copy are not where they were expected, so no new sheet was made. Add the sheet by hand first.";
        let shape = self.shape(places, keys, parts, 0).ok_or(NO)?;
        let last = self.shape(places, keys, parts, parts.len() - 1).ok_or(NO)?;
        let source = parts[0].place.flat;
        let sheet = &self.book.sheets[source.sheet];
        let (c1, c2) = ends(&source.table).ok_or(NO)?;
        let (from, to) = (shape.end + shape.k + 1, last.end + last.k);
        // a list beside the blocks would lose its rows
        let beside = tables.iter().any(|t| {
            ends(t).is_some_and(|(a, b)| b < c1 || a > c2)
                && t.body.iter().any(|l| l.r >= shape.start && l.r <= to)
        });
        if beside {
            return Err(NO.into());
        }
        let broken = |s: &SheetX| {
            s.rows
                .values()
                .flat_map(|r| r.cells.values())
                .filter(|x| x.inner.contains("#REF!"))
                .count()
        };
        let before = broken(s);
        if to >= from {
            let sh = Shift {
                sheet: self.head.sheets[pos].0.clone(),
                columns: false,
                at: from,
                n: -((to + 1 - from) as i64),
                grow: 0,
                first: shape.first,
                lo: 0,
                hi: 16_383,
            };
            self.close(pos, s.clone());
            self.shift(pos, s, &sh);
        }
        let mut done = vec![false; label.len()];
        for r in shape.start..shape.first {
            for raw in sheet
                .index
                .get(&r)
                .iter()
                .flat_map(|k| &sheet.rows[**k].cells)
            {
                if let Some(v) = relabel(&raw.value, &parts[0].label, label, &source.ctx, &mut done)
                {
                    let x = self.cell(&v, raw.style, None);
                    s.put(r, raw.c, x);
                    // the line is done; the titles above it follow the month
                    flat.table.last_seen = r;
                }
            }
        }
        if (0..label.len()).any(|i| !done[i] && parts[0].label[i] != label[i]) {
            return Err(NO.into());
        }
        let one = Table {
            body: parts[0].body.clone(),
            ..source.table.clone()
        };
        let gone = self
            .empty_list(&one, std::slice::from_ref(&one), s, pos)
            .map_or(0, |g| g.n);
        if broken(s) > before {
            return Err(NO.into());
        }
        flat.table.body.clear();
        flat.table.totals = (shape.end + 1..=shape.end + shape.k)
            .map(|r| r - gone)
            .collect();
        // the next records go right under the line, or under the headings below it
        flat.table.head = source.table.head.map(|h| (h.0, shape.first - 1));
        flat.marks.clear();
        Ok(())
    }
    /// Returns the first row taken out and how many.
    fn empty_list(&mut self, t: &Table, all: &[Table], s: &mut SheetX, pos: usize) -> Option<Gone> {
        let (Some((c1, c2)), Some(first), Some(last)) = (
            ends(t),
            t.body.first().map(|l| l.r),
            t.body.last().map(|l| l.r),
        ) else {
            return None;
        };
        let mut last = last;
        // lists beside this one keep their rows: only the columns between them move
        let (mut lo, mut hi) = (0, 16_383);
        for o in all {
            let Some((a, b)) = ends(o) else { continue };
            let end = o.last_seen.max(o.body.last().map_or(0, |l| l.r));
            if end >= first && o.head.is_some_and(|h| h.0 <= last) {
                if b < c1 {
                    lo = lo.max(b + 1);
                } else if a > c2 {
                    hi = hi.min(a - 1);
                }
            }
        }
        let alone = (lo, hi) == (0, 16_383);
        let free = alone
            || !s
                .merges()
                .iter()
                .any(|m| m[2] > first && (m[1] < lo && m[3] >= lo || m[1] <= hi && m[3] > hi));
        let part = Shift {
            sheet: self.head.sheets[pos].0.clone(),
            columns: false,
            at: first,
            n: 0,
            grow: 0,
            first,
            lo,
            hi,
        };
        // totals between the records: the last group stays, its total still has rows to add up
        let inner = t.totals.iter().filter(|r| **r > first && **r < last).max();
        let group = inner.and_then(|q| t.body.iter().map(|l| l.r).find(|r| r > q));
        let count = last - first;
        if let (true, Some(b)) = (free, group) {
            let sh = Shift {
                n: -((b - first) as i64),
                ..part.clone()
            };
            self.close(pos, s.clone());
            self.shift(pos, s, &sh);
            last -= b - first;
        }
        let sheet_rows: Vec<u32> = s.rows.range(first..=last).map(|r| *r.0).collect();
        for r in &sheet_rows {
            for c in c1..=c2 {
                if *r != first || s.cell(*r, c).is_some_and(|x| !x.has_formula()) {
                    s.clear(*r, c);
                } else if s.cell(*r, c).is_some_and(|x| x.has_formula()) {
                    if let Some(x) = s.row(*r).cells.get_mut(&c) {
                        if let Some(f) = formula_of(&x.inner) {
                            x.inner = x.inner[f.at.0..f.at.1].to_string();
                            x.attrs = style_attr(x.style().unwrap_or(0));
                        }
                    }
                }
            }
            if *r == first || !alone {
                let row = s.row(*r);
                row.attrs = drop_hidden(&row.attrs);
            }
        }
        if free && last > first {
            let sh = Shift {
                at: first + 1,
                n: -((last - first) as i64),
                ..part
            };
            // merged cells inside the records go with them
            self.close(pos, s.clone());
            self.shift(pos, s, &sh);
        }
        (free && count > 0).then_some(Gone {
            at: first + 1,
            n: count,
            lo,
            hi,
        })
    }
    /// Rows of a list that hold nothing any more on the whole sheet, because something wide stands under two lists.
    fn empty_rows(&mut self, t: &Table, s: &mut SheetX, pos: usize) -> Option<Gone> {
        let (first, last) = (t.body.first()?.r, t.body.last()?.r);
        let idle = |s: &SheetX, r: &u32| {
            s.rows
                .get(r)
                .is_none_or(|x| x.cells.values().all(|x| x.is_empty()))
        };
        let n = (first + 1..=last).rev().take_while(|r| idle(s, r)).count() as u32;
        if n == 0 {
            return None;
        }
        let at = last + 1 - n;
        let sh = Shift {
            sheet: self.head.sheets[pos].0.clone(),
            columns: false,
            at,
            n: -(n as i64),
            grow: 0,
            first,
            lo: 0,
            hi: 16_383,
        };
        self.close(pos, s.clone());
        self.shift(pos, s, &sh);
        Some(Gone {
            at,
            n,
            lo: 0,
            hi: 16_383,
        })
    }
    fn empty_days(&mut self, f: &Flat, s: &mut SheetX) {
        let Some(x) = &f.cross else { return };
        for l in &f.table.body {
            for c in x.days.iter().flat_map(|b| b.cols.iter().flatten()) {
                let c = f.table.cols[*c].c;
                let bad = self.book.sheets[f.sheet]
                    .get(l.r, c)
                    .and_then(|x| x.formula.as_ref())
                    .is_some_and(|f| risky(f));
                if s.cell(l.r, c).is_some_and(|x| !x.has_formula() || bad) {
                    s.clear(l.r, c);
                }
            }
        }
        // a total typed behind the days is one of the old month
        let days: Vec<usize> = x
            .days
            .iter()
            .flat_map(|b| b.cols.iter().flatten().copied())
            .collect();
        let last = days.iter().max().copied().unwrap_or(0);
        for (j, c) in f.table.cols.iter().enumerate().skip(last + 1) {
            let typed = |l: &&Line| {
                s.cell(l.r, c.c)
                    .is_some_and(|x| !x.has_formula() && !x.is_empty())
            };
            let numbers = f.table.body.iter().filter(typed).all(|l| {
                let v = self.book.sheets[f.sheet].get(l.r, c.c).map(|x| &x.value);
                v.is_some_and(|v| v.as_f64().is_some())
            });
            if numbers && !x.entity.contains(&j) {
                for l in &f.table.body {
                    if s.cell(l.r, c.c).is_some_and(|x| !x.has_formula()) {
                        s.clear(l.r, c.c);
                    }
                }
            }
        }
        // results of the old days are not results of the new ones
        let after = f.table.head.map_or(0, |h| h.1);
        let rows: Vec<u32> = s.rows.range(after + 1..).map(|r| *r.0).collect();
        for r in rows {
            let with: Vec<(u32, String, u32)> = s.rows[&r]
                .cells
                .iter()
                .filter(|(_, x)| x.inner.contains("<v") || x.inner.contains(":v>"))
                .filter_map(|(c, x)| {
                    formula_of(&x.inner).map(|f| {
                        (
                            *c,
                            x.inner[f.at.0..f.at.1].to_string(),
                            x.style().unwrap_or(0),
                        )
                    })
                })
                .collect();
            for (c, inner, style) in with {
                s.put(
                    r,
                    c,
                    CellX {
                        attrs: style_attr(style),
                        inner,
                    },
                );
            }
        }
    }
    /// Gives the day blocks of a copied sheet the days of the new month.
    #[allow(clippy::too_many_arguments)]
    fn new_days(
        &mut self,
        f: &Flat,
        x: &crate::cross::Cross,
        s: &mut SheetX,
        pos: usize,
        old: NaiveDate,
        day: NaiveDate,
        asked: &[NaiveDate],
        flat: &mut Flat,
    ) -> Result<(), String> {
        let have: Vec<NaiveDate> = x.days.iter().filter_map(|b| b.key.as_date()).collect();
        let month = |d: NaiveDate| -> Vec<NaiveDate> {
            d.iter_days()
                .take_while(|e| e.month() == d.month())
                .collect()
        };
        let whole = month(old.with_day(1).unwrap_or(old));
        let off: Vec<chrono::Weekday> = (0..7)
            .filter_map(|k| chrono::Weekday::try_from(k as u8).ok())
            .filter(|w| have.len() >= 14 && !have.iter().any(|d| d.weekday() == *w))
            .collect();
        let reach = whole.iter().filter(|d| !off.contains(&d.weekday())).count();
        let want: Vec<NaiveDate> = if x.months {
            return Err("A new year sheet for months across is not supported yet.".into());
        } else if have.iter().any(|d| d.month() != old.month()) {
            // a pay month: the same days some months on
            let on = (day.year() - old.year()) * 12 + day.month() as i32 - old.month() as i32;
            let on = chrono::Months::new(on.max(0) as u32);
            let start = have[0].checked_add_months(on).unwrap_or(day);
            let end = have[have.len() - 1].checked_add_months(on).unwrap_or(day);
            start.iter_days().take_while(|d| *d <= end).collect()
        } else if have.len() + 3 >= reach && have.len() >= 14 {
            month(day)
                .into_iter()
                .filter(|d| !off.contains(&d.weekday()))
                .collect()
        } else {
            let mut v = asked.to_vec();
            v.sort_unstable();
            v.dedup();
            v
        };
        let runs = runs(f)
            .ok_or("The columns of the days do not stand together, so no new sheet was made.")?;
        if want.is_empty() {
            return Err("There is no day to put on a new sheet.".into());
        }
        let mut here = f.clone();
        here.sheet = pos;
        for run in &runs {
            let width = run[0].1;
            let first = run.iter().map(|r| r.0).min().unwrap_or(0);
            let mut starts: Vec<u32> = run.iter().map(|r| r.0).collect();
            // the free column before each day goes with it
            let gap = free_between(&self.book.sheets[f.sheet], &f.table, &starts, width);
            while starts.len() > want.len() {
                let Some(a) = starts.pop() else { break };
                self.close(pos, s.clone());
                let sh = Shift {
                    sheet: self.head.sheets[pos].0.clone(),
                    columns: true,
                    at: a - gap,
                    n: -((width + gap) as i64),
                    grow: 0,
                    first,
                    lo: 0,
                    hi: 1_048_575,
                };
                self.shift(pos, s, &sh);
            }
            while starts.len() < want.len() {
                let a = starts[starts.len() - 1];
                self.close(pos, s.clone());
                // the copy has the same cells as the sheet that was read, so its formulas can be looked up there
                let block = (a - gap, a + width - 1);
                self.insert_block(&here, s, pos, block, a + width, first)?;
                starts.push(a + width + gap);
            }
            // every block says its new day
            for (k, d) in want.iter().enumerate() {
                let j = k.min(have.len() - 1);
                // a heading that is no day is written like its neighbour
                for j in [Some(j), j.checked_sub(1), Some(j + 1)]
                    .into_iter()
                    .flatten()
                    .filter(|j| *j < have.len())
                {
                    if self.date_headings(
                        f,
                        s,
                        run[j].0,
                        (starts[j], width),
                        starts[k],
                        have[j],
                        *d,
                    ) {
                        break;
                    }
                }
            }
        }
        // the layout of the new sheet
        let before = |c: u32| -> i64 {
            let one = |run: &Vec<(u32, u32)>| -> i64 {
                let gone = run.iter().skip(want.len()).filter(|r| r.0 < c).count() as i64;
                let more = want.len().saturating_sub(run.len()) as i64;
                let more = if run[run.len() - 1].0 < c { more } else { 0 };
                run[0].1 as i64 * (more - gone)
            };
            runs.iter().map(one).sum()
        };
        let days: Vec<u32> = runs.iter().flatten().flat_map(|r| r.0..r.0 + r.1).collect();
        let t = &mut flat.table;
        let mut cols: Vec<Option<crate::detect::Col>> = t
            .cols
            .iter()
            .map(|c| {
                (!days.contains(&c.c)).then(|| crate::detect::Col {
                    c: (c.c as i64 + before(c.c)) as u32,
                    ..c.clone()
                })
            })
            .collect();
        // old position of a column that stays, to its new one
        let mut place = vec![0; cols.len()];
        let mut kept = vec![];
        for (j, c) in cols.iter_mut().enumerate() {
            if let Some(c) = c.take() {
                place[j] = kept.len();
                kept.push(c);
            }
        }
        let source = &f.table.cols;
        let mut blocks: Vec<crate::cross::Block> = vec![];
        for (k, d) in want.iter().enumerate() {
            let mut b = crate::cross::Block {
                key: Value::Date(*d),
                was: None,
                cols: vec![None; x.measures.len()],
            };
            for (m, old) in x.days[0].cols.iter().enumerate() {
                let Some(old) = old.map(|j| source[j].c) else {
                    continue;
                };
                let Some(run) = runs.iter().find(|r| old >= r[0].0 && old < r[0].0 + r[0].1) else {
                    continue;
                };
                // the days there were stay where they are; more follow the last one
                let near = k.min(run.len() - 1);
                let on = (k - near) as i64 * run[0].1 as i64;
                let c = run[near].0 as i64 + before(run[0].0) + (old - run[0].0) as i64 + on;
                b.cols[m] = Some(kept.len());
                kept.push(crate::detect::Col {
                    c: c as u32,
                    levels: vec![],
                });
            }
            blocks.push(b);
        }
        for h in &mut flat.fields {
            h.c = (h.c as i64 + before(h.c)) as u32;
        }
        t.cols = kept;
        // the cells of a table go from left to right
        let mut order: Vec<usize> = (0..t.cols.len()).collect();
        order.sort_by_key(|j| t.cols[*j].c);
        let mut now = vec![0; order.len()];
        for (to, from) in order.iter().enumerate() {
            now[*from] = to;
        }
        t.cols = order.iter().map(|j| t.cols[*j].clone()).collect();
        if let Some(y) = &mut flat.cross {
            y.entity.iter_mut().for_each(|e| *e = now[place[*e]]);
            blocks
                .iter_mut()
                .for_each(|b| b.cols.iter_mut().flatten().for_each(|j| *j = now[*j]));
            y.days = blocks;
        }
        Ok(())
    }
    /// Copies what hangs on a sheet: tables, drawings with their charts. Comments stay with the old records.
    fn copy_relations(&mut self, from: &str, to: &str, s: &mut SheetX, old: &str, name: &str) {
        let Some(x) = self.pack.get(&rels_name(from)) else {
            return;
        };
        let rels = self.pack.rels(from);
        let mut out = String::new();
        let mut last = 0;
        for t in Scan::new(&x).filter(|t| t.name == "Relationship" && t.kind != Kind::Close) {
            out.push_str(&x[last..t.start]);
            last = t.end;
            let id = t.attr("Id").unwrap_or_default().into_owned();
            let Some(r) = rels.iter().find(|r| r.id == id) else {
                continue;
            };
            match r.kind.as_str() {
                "hyperlink" => out.push_str(&x[t.start..t.end]),
                "table" => {
                    let new = self.pack.free("xl/tables/table", ".xml");
                    let Some(text) = self.pack.get(&r.target) else {
                        continue;
                    };
                    let ids: Vec<u32> = self
                        .pack
                        .names()
                        .iter()
                        .filter(|n| n.starts_with("xl/tables/"))
                        .cloned()
                        .collect::<Vec<_>>()
                        .iter()
                        .filter_map(|n| {
                            Scan::new(&self.pack.get(n)?)
                                .find(|t| t.name == "table")?
                                .num("id")
                        })
                        .collect();
                    let id_new = ids.iter().max().copied().unwrap_or(0) + 1;
                    let Some((a, b)) = Scan::new(&text)
                        .find(|t| t.name == "table")
                        .map(|t| (t.start, t.end))
                    else {
                        continue;
                    };
                    let label = format!("Table_{id_new}");
                    let old_label = Scan::new(&text)
                        .find(|t| t.name == "table")
                        .and_then(|t| t.attr("displayName").map(|n| n.into_owned()))
                        .unwrap_or_default();
                    let mut tag = with_attr(&text[a..b], "id", Some(&id_new.to_string()));
                    tag = with_attr(&tag, "name", Some(&label));
                    tag = with_attr(&tag, "displayName", Some(&label));
                    let body = &text[b..];
                    let body = if old_label.is_empty() {
                        body.to_string()
                    } else {
                        body.replace(&format!("{old_label}["), &format!("{label}["))
                    };
                    self.pack.set(&new, text[..a].to_string() + &tag + &body);
                    if !old_label.is_empty() {
                        for row in s.rows.clone() {
                            for (c, cell) in row.1.cells {
                                if cell.inner.contains(&format!("{old_label}[")) {
                                    if let Some(k) = s.row(row.0).cells.get_mut(&c) {
                                        k.inner = k.inner.replace(
                                            &format!("{old_label}["),
                                            &format!("{label}["),
                                        );
                                    }
                                }
                            }
                        }
                    }
                    self.pack.add_content_type(
                        &new,
                        "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml",
                    );
                    out.push_str(&relation(&id, "table", &new));
                }
                "drawing" => {
                    let new = self.pack.free("xl/drawings/drawing", ".xml");
                    let Some(text) = self.pack.get(&r.target) else {
                        continue;
                    };
                    self.pack.set(&new, text);
                    self.pack.add_content_type(
                        &new,
                        "application/vnd.openxmlformats-officedocument.drawing+xml",
                    );
                    if let Some(dx) = self.pack.get(&rels_name(&r.target)) {
                        let inner = self.pack.rels(&r.target);
                        let mut made = String::new();
                        let mut end = 0;
                        for d in Scan::new(&dx)
                            .filter(|t| t.name == "Relationship" && t.kind != Kind::Close)
                        {
                            made.push_str(&dx[end..d.start]);
                            end = d.end;
                            let did = d.attr("Id").unwrap_or_default().into_owned();
                            let Some(ir) = inner.iter().find(|r| r.id == did) else {
                                continue;
                            };
                            if ir.kind == "chart" {
                                let chart = self.pack.free("xl/charts/chart", ".xml");
                                if let Some(cx) = self.pack.get(&ir.target) {
                                    let kind = self.pack.content_type(&ir.target).unwrap_or("application/vnd.openxmlformats-officedocument.drawingml.chart+xml".into());
                                    self.pack.set(&chart, rename_refs(&cx, old, name));
                                    self.pack.add_content_type(&chart, &kind);
                                    made.push_str(&relation(&did, "chart", &chart));
                                }
                            } else if d.attr("TargetMode").is_some() {
                                made.push_str(&dx[d.start..d.end]);
                            } else {
                                made.push_str(&relation(&did, &ir.kind, &ir.target));
                            }
                        }
                        made.push_str(&dx[end..]);
                        self.pack.set(&rels_name(&new), made);
                    }
                    out.push_str(&relation(&id, "drawing", &new));
                }
                _ => {
                    // comments, printer settings, pivots: their mention in the sheet goes too
                    s.tail = without_relation(&s.tail, &id);
                }
            }
        }
        out.push_str(&x[last..]);
        self.pack.set(&rels_name(to), out);
        s.tail = rename_refs(&s.tail, old, name);
    }
    /// Lists the new sheet in the workbook.
    fn register(
        &mut self,
        part: &str,
        old: &str,
        name: &str,
        source: usize,
        pos: usize,
    ) -> Result<(), String> {
        let wb = self.head.part.clone();
        let bad = "The list of sheets could not be read.";
        let rx = self.pack.get(&rels_name(&wb)).ok_or(bad)?;
        let mut n = 1;
        while rx.contains(&format!("\"rIdNew{n}\"")) {
            n += 1;
        }
        let id = format!("rIdNew{n}");
        let end = Scan::new(&rx)
            .filter(|t| t.name == "Relationships" && t.kind == Kind::Close)
            .last()
            .ok_or(bad)?
            .start;
        self.pack.set(
            &rels_name(&wb),
            format!(
                "{}{}{}",
                &rx[..end],
                relation(&id, "worksheet", part),
                &rx[end..]
            ),
        );

        let x = self.pack.get(&wb).ok_or(bad)?;
        let tags: Vec<(usize, usize, u32, String)> = Scan::new(&x)
            .filter(|t| t.name == "sheet" && t.kind != Kind::Close)
            .map(|t| {
                (
                    t.start,
                    t.end,
                    t.num("sheetId").unwrap_or(0),
                    t.attr("name").unwrap_or_default().into_owned(),
                )
            })
            .collect();
        let at = tags.iter().position(|t| t.3 == old).ok_or(bad)?;
        let next = tags.iter().map(|t| t.2).max().unwrap_or(0) + 1;
        let tag = &x[tags[at].0..tags[at].1];
        let rid = crate::xml::attrs(tag.trim_start_matches(|c| c != ' '))
            .find(|a| a.0.ends_with(":id"))
            .map(|a| a.0.to_string())
            .ok_or(bad)?;
        let mut new = with_attr(tag, "name", Some(name));
        new = with_attr(&new, "sheetId", Some(&next.to_string()));
        new = with_attr(&new, &rid, Some(&id));
        let place = if pos > source { tags[at].1 } else { tags[at].0 };
        // sheets that are not worksheets count in the order too
        let order = if pos > source { at + 1 } else { at };
        let x = format!("{}{new}{}", &x[..place], &x[place..]);
        let mut out = String::new();
        let mut last = 0;
        let mut s = Scan::new(&x);
        while let Some(t) = s.next() {
            if t.kind == Kind::Close {
                continue;
            }
            if t.name == "definedName" {
                if let Some(k) = t.num("localSheetId") {
                    let k = k as usize;
                    out.push_str(&x[last..t.start]);
                    let tag = &x[t.start..t.end];
                    let moved = if k >= order { k + 1 } else { k };
                    let moved_tag = with_attr(tag, "localSheetId", Some(&moved.to_string()));
                    let body_from = s.at;
                    let body = s.text().into_owned();
                    let close = s.next().map_or(s.at, |c| c.end);
                    let whole = &x[body_from..close];
                    out.push_str(&moved_tag);
                    out.push_str(whole);
                    if k == at {
                        let close_tag = &whole[whole.rfind("</").unwrap_or(0)..];
                        out.push_str(&with_attr(tag, "localSheetId", Some(&order.to_string())));
                        out.push_str(&escape(&roll_refs(&body, old, name, None)));
                        out.push_str(close_tag);
                    }
                    last = close;
                }
            } else if t.name == "workbookView" {
                if let Some(k) = t.num("activeTab").filter(|k| *k as usize >= order) {
                    out.push_str(&x[last..t.start]);
                    out.push_str(&with_attr(
                        &x[t.start..t.end],
                        "activeTab",
                        Some(&(k + 1).to_string()),
                    ));
                    last = t.end;
                }
            }
        }
        out.push_str(&x[last..]);
        self.pack.set(&wb, out);
        Ok(())
    }
}

/// The columns of the days, `(first column, width)` per day, for each group of measures that stand together; the
/// group furthest right comes first, so that changes do not move the others.
fn runs(f: &Flat) -> Option<Vec<Vec<(u32, u32)>>> {
    let x = f.cross.as_ref()?;
    let of = |b: &crate::cross::Block| -> Option<Vec<u32>> {
        b.cols
            .iter()
            .map(|c| c.map(|c| f.table.cols[c].c))
            .collect()
    };
    let days: Vec<Vec<u32>> = x.days.iter().map(of).collect::<Option<_>>()?;
    let n = days.first()?.len();
    let mut cuts = vec![0];
    cuts.extend((1..n).filter(|m| !days.iter().all(|d| d[*m] == d[*m - 1] + 1)));
    cuts.push(n);
    let mut out: Vec<Vec<(u32, u32)>> = cuts
        .windows(2)
        .map(|w| {
            days.iter()
                .map(|d| (d[w[0]], (w[1] - w[0]) as u32))
                .collect()
        })
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(r[0].0));
    // groups may not reach into each other
    let clear = out
        .windows(2)
        .all(|w| w[1].iter().all(|l| w[0].iter().all(|r| l.0 + l.1 <= r.0)));
    clear.then_some(out)
}
/// Empty columns between one day and the next, the same number everywhere.
fn free_between(sheet: &Sheet, t: &Table, starts: &[u32], width: u32) -> u32 {
    let gap = |w: &[u32]| w[1].checked_sub(w[0] + width);
    let Some(Some(n)) = starts.windows(2).map(gap).next().filter(|n| *n > Some(0)) else {
        return 0;
    };
    let (Some((top, _)), true) = (t.head, starts.windows(2).all(|w| gap(w) == Some(n))) else {
        return 0;
    };
    let mut free = starts.windows(2).flat_map(|w| w[0] + width..w[1]);
    let free = free.all(|c| {
        (top..=t.last_seen).all(|r| {
            let x = sheet.get(r, c);
            x.is_none_or(|x| x.value.is_blank() && x.formula.is_none())
        })
    });
    if free {
        n
    } else {
        0
    }
}
pub(crate) fn ends(t: &Table) -> Option<(u32, u32)> {
    Some((t.cols.first()?.c, t.cols.last()?.c))
}
pub(crate) fn style_attr(s: u32) -> String {
    if s == 0 {
        String::new()
    } else {
        format!(" s=\"{s}\"")
    }
}
fn drop_hidden(attrs: &str) -> String {
    crate::xml::attrs(attrs)
        .filter(|a| !matches!(a.0, "hidden" | "collapsed" | "outlineLevel"))
        .map(|(n, v)| format!(" {n}=\"{v}\""))
        .collect()
}
fn number_in(s: &SheetX, r: u32, c: u32) -> Option<f64> {
    let x = s.cell(r, c)?;
    let mut sc = Scan::new(&x.inner);
    sc.by_ref()
        .find(|t| t.name == "v" && t.kind == Kind::Open)?;
    sc.text().trim().parse().ok()
}
fn plain_text(g: &crate::detect::Grid, r: u32, c: u32) -> String {
    g.at(r, c)
        .map_or(String::new(), |x| text::norm(&show(&x.0.value)))
}
/// Entity columns that tell the rows apart: the first single one that does, else all of them.
fn identity_or_all(g: &crate::detect::Grid, t: &Table, x: &crate::cross::Cross) -> Vec<usize> {
    let who = identity(g, t, x);
    if who.is_empty() {
        (0..x.entity.len()).collect()
    } else {
        who
    }
}
fn identity(g: &crate::detect::Grid, t: &Table, x: &crate::cross::Cross) -> Vec<usize> {
    let serial = serial_columns(g.sheet, t);
    let values = |k: usize| -> Vec<String> {
        t.body
            .iter()
            .map(|l| plain_text(g, l.r, t.cols[x.entity[k]].c))
            .filter(|v| !v.is_empty())
            .collect()
    };
    let unique = |k: usize| {
        let mut v = values(k);
        let n = v.len();
        v.sort();
        v.dedup();
        n > 0 && n == t.body.len() && v.len() == n
    };
    let n = x.entity.len();
    if let Some(k) = (0..n).find(|k| !serial.contains(&t.cols[x.entity[*k]].c) && unique(*k)) {
        return vec![k];
    }
    (0..n)
        .filter(|k| {
            !serial.contains(&t.cols[x.entity[*k]].c) && values(*k).len() * 2 > t.body.len()
        })
        .collect()
}
/// Columns that only number the rows.
fn serial_columns(sheet: &Sheet, t: &Table) -> Vec<u32> {
    t.cols
        .iter()
        .filter(|c| {
            let v: Vec<f64> = t
                .body
                .iter()
                .filter_map(|l| sheet.get(l.r, c.c))
                .filter(|x| x.formula.is_none())
                .filter_map(|x| x.value.as_f64())
                .collect();
            let named = {
                let n = text::norm(&heading(c));
                n.starts_with("sr")
                    || n.starts_with("sno")
                    || n.starts_with("sl")
                    || n.starts_with("serial")
                    || n == "no"
                    || n == "#"
            };
            let steps = v.windows(2).filter(|w| w[1] - w[0] == 1.0).count();
            v.len() == t.body.len()
                && (v.len() >= 3 && steps * 10 >= (v.len() - 1) * 9 && (named || v[0] == 1.0)
                    || named && v.len() <= 2 && !v.is_empty())
        })
        .map(|c| c.c)
        .collect()
}
/// The formula most of the last records hold in a column, and the row it was taken from.
fn column_formula(sheet: &Sheet, recent: &[u32], c: u32) -> Option<(String, u32)> {
    let cells: Vec<(u32, Option<&str>)> = recent
        .iter()
        .filter_map(|r| sheet.get(*r, c).map(|x| (*r, x.formula.as_deref())))
        .collect();
    let forms: Vec<(u32, &str)> = cells
        .iter()
        .filter_map(|(r, f)| Some((*r, (*f)?)))
        .collect();
    if forms.len() * 2 <= cells.len() || forms.is_empty() {
        return None;
    }
    // the commonest one: the last row may be an exception
    let rel: Vec<String> = forms
        .iter()
        .map(|(r, f)| formula::relative(f, *r, c))
        .collect();
    let best = (0..rel.len()).max_by_key(|i| {
        (
            rel.iter().filter(|x| **x == rel[*i]).count(),
            usize::MAX - *i,
        )
    })?;
    Some((forms[best].1.to_string(), forms[best].0))
}
/// The formula that waits in the first line of an empty list.
fn ready(sheet: &Sheet, first: u32, c: u32, empty: bool) -> Option<(String, u32)> {
    let f = sheet.get(first, c)?.formula.as_ref()?;
    empty.then(|| (f.to_string(), first))
}
/// A number, or a date as the number Excel keeps.
fn plain(v: &Value, from1904: bool) -> Option<String> {
    let day = |t: NaiveDateTime| {
        let base = if from1904 {
            NaiveDate::from_ymd_opt(1904, 1, 1)
        } else {
            NaiveDate::from_ymd_opt(1899, 12, 30)
        }?
        .and_hms_opt(0, 0, 0)?;
        let mut n = (t - base).num_seconds() as f64 / 86_400.0;
        if !from1904 && n < 61.0 {
            n -= 1.0;
        }
        Some(n)
    };
    let n = match v {
        Value::Date(d) => day(d.and_hms_opt(0, 0, 0)?)?,
        Value::DateTime(t) => day(*t)?,
        v => v.as_f64()?,
    };
    n.is_finite().then(|| n.to_string())
}
fn clock(t: &str) -> Option<f64> {
    if !text::is_clock(t) || t.contains(|c: char| c.is_alphabetic()) {
        return None;
    }
    let v: Vec<f64> = t.split(':').filter_map(|x| x.trim().parse().ok()).collect();
    Some((v.first()? * 3600.0 + v.get(1)? * 60.0 + v.get(2).unwrap_or(&0.0)) / 86_400.0)
}
/// A date written like the sample: `14/07/2026`, `14-Jul-26`.
fn text_date(sample: &str, d: NaiveDate) -> Option<String> {
    let old = text::full_date(sample, false)?.as_date()?;
    rename(sample, old, d, Period::Day, false)
}
/// One heading of a day, for another day.
fn new_day(v: &Value, old: NaiveDate, day: NaiveDate, months: bool) -> Option<Value> {
    let kind = if months { Period::Month } else { Period::Day };
    match v {
        Value::Date(d) if *d == old => Some(Value::Date(day)),
        Value::DateTime(t) if t.date() == old => Some(Value::Date(day)),
        Value::Int(n) if *n == old.day() as i64 && !months => Some(Value::Int(day.day() as i64)),
        Value::Text(t) => {
            if let Some(w) = short_day(t, old, day) {
                return Some(Value::text(w));
            }
            rename(t, old, day, kind, false).map(Value::text)
        }
        _ => None,
    }
}
/// `Mon`, `MONDAY`, `M` for another day.
fn short_day(t: &str, old: NaiveDate, day: NaiveDate) -> Option<String> {
    let full = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    let w = full[old.weekday().num_days_from_monday() as usize];
    let t = t.trim();
    if t.is_empty()
        || !w.to_lowercase().starts_with(&t.to_lowercase())
        || !t.chars().all(|c| c.is_alphabetic())
    {
        return None;
    }
    let n = full[day.weekday().num_days_from_monday() as usize];
    let n = if t.len() == w.len() {
        n
    } else {
        &n[..t.len().min(n.len())]
    };
    Some(cased(t, n))
}
fn cased(like: &str, word: &str) -> String {
    let caps = like.chars().filter(|c| c.is_uppercase()).count();
    if caps == like.chars().count() && caps > 1 {
        word.to_uppercase()
    } else if like.starts_with(|c: char| c.is_uppercase()) {
        word.to_string()
    } else {
        word.to_lowercase()
    }
}
/// A name or title that says one period, saying another: `JUL 26` to `AUG 26`. `None` when the old period is not in it.
pub(crate) fn rename(
    s: &str,
    old: NaiveDate,
    new: NaiveDate,
    kind: Period,
    long: bool,
) -> Option<String> {
    let cs: Vec<char> = s.chars().collect();
    let mut runs: Vec<(usize, usize, u8)> = vec![];
    let class = |c: char| {
        if c.is_ascii_digit() {
            1
        } else if c.is_alphabetic() {
            2
        } else {
            0
        }
    };
    for (i, c) in cs.iter().enumerate() {
        let k = class(*c);
        match runs.last_mut() {
            Some(r) if r.2 == k && k != 0 => r.1 = i + 1,
            _ => runs.push((i, i + 1, k)),
        }
    }
    let text = |r: &(usize, usize, u8)| cs[r.0..r.1].iter().collect::<String>();
    // `Mar-Apr` to `May-Jun`
    let more = readings(s)
        .iter()
        .find(|w| w.m == Some(old.month()))
        .and_then(|w| w.until.filter(|u| *u <= 12))
        .map_or(0, |u| (u + 12 - old.month()) % 12);
    let month_of = |w: &str| {
        (0..=more).find_map(|k| {
            let on = |m: u32| (m + k - 1) % 12 + 1;
            text::month_word(w, on(old.month()), on(new.month()), long)
        })
    };
    let words = runs
        .iter()
        .any(|r| r.2 == 2 && month_of(&text(r)).is_some());
    let numbers: Vec<usize> = (0..runs.len()).filter(|i| runs[*i].2 == 1).collect();
    let value = |i: usize| text(&runs[i]).parse::<i64>().unwrap_or(-1);
    let us = readings(s).first().is_some_and(|w| w.us);
    let last_old = last_of_month(old);
    let (mut did_d, mut did_m, mut did_y) = (false, words, false);
    let mut out: Vec<String> = runs.iter().map(text).collect();
    let mut changed = false;
    for (k, &i) in numbers.iter().enumerate() {
        let v = value(i);
        let len = runs[i].1 - runs[i].0;
        // 2026-27: a book year
        let partner = |j: usize| {
            numbers.get(j).is_some_and(|n| {
                (v + 1) % 100 == value(*n) % 100
                    && v > 12
                    && (v == old.year() as i64
                        || v == old.year() as i64 % 100
                        || v + 1 == old.year() as i64
                        || v + 1 == old.year() as i64 % 100)
                    && runs[*n].0 == runs[i].1 + 1
            })
        };
        let back = k > 0 && {
            let u = value(numbers[k - 1]);
            u > 12
                && (u + 1) % 100 == v % 100
                && runs[i].0 == runs[numbers[k - 1]].1 + 1
                && len == 2
        };
        if partner(k + 1) || back {
            continue;
        }
        let pad = |n: i64| {
            if len >= 2 {
                format!("{n:0len$}")
            } else {
                n.to_string()
            }
        };
        let day_kind = matches!(kind, Period::Day | Period::Week);
        let is_day = |d: bool| day_kind && !d && v == old.day() as i64 && len <= 2;
        let is_month = |m: bool| !m && v == old.month() as i64 && len <= 2;
        let to = if len == 4 && v == old.year() as i64 {
            did_y = true;
            Some(new.year().to_string())
        } else if us && is_month(did_m) {
            did_m = true;
            Some(pad(new.month() as i64))
        } else if kind == Period::Month
            && words
            && i == 0
            && is_month(false)
            && runs
                .iter()
                .find(|r| r.2 == 2)
                .map(&text)
                .as_deref()
                .and_then(month_of)
                .is_some()
        {
            // `06 June`: the number of the month in front
            Some(pad(new.month() as i64))
        } else if is_day(did_d) {
            did_d = true;
            Some(pad(new.day() as i64))
        } else if is_month(did_m) && (day_kind || numbers.len() <= 2 || k > 0 || cs.len() < 9) {
            did_m = true;
            Some(pad(new.month() as i64))
        } else if len == 2 && !did_y && v == old.year() as i64 % 100 && (did_m || words) {
            did_y = true;
            Some(format!("{:02}", new.year() % 100))
        } else if kind == Period::Month && v == last_old as i64 && k > 0 {
            // `01/07/2026 to 31/07/2026`
            did_m = words;
            did_y = false;
            Some(last_of_month(new).to_string())
        } else if kind == Period::Week
            && i >= 1
            && runs[..i]
                .iter()
                .rev()
                .find(|r| r.2 == 2)
                .is_some_and(|r| matches!(text(r).to_lowercase().as_str(), "week" | "wk" | "w"))
            && v == old.iso_week().week() as i64
        {
            Some(pad(new.iso_week().week() as i64))
        } else {
            None
        };
        if let Some(t) = to {
            changed |= t != out[i];
            out[i] = t;
        }
    }
    for (i, r) in runs.iter().enumerate().filter(|(_, r)| r.2 == 2) {
        let w = text(r);
        if let Some(t) = month_of(&w) {
            let mut c = t.chars();
            let t: String = c.next().into_iter().flat_map(char::to_uppercase).collect();
            out[i] = cased(&w, &(t + c.as_str()));
            changed = true;
        } else if matches!(kind, Period::Day)
            && text::weekday(&w) == Some(old.weekday().num_days_from_monday())
        {
            if let Some(t) = short_day(&w, old, new) {
                out[i] = t;
            }
        }
    }
    (changed || old == new).then(|| out.concat())
}
fn last_of_month(d: NaiveDate) -> u32 {
    (28..=31)
        .rev()
        .find(|n| d.with_day(*n).is_some())
        .unwrap_or(28)
}
/// A title over a list for the new period, when it says the old one.
pub(crate) fn sum_of(c: u32, (a, b): (u32, u32), style: u32) -> CellX {
    CellX {
        attrs: style_attr(style),
        inner: format!("<f>SUM({}:{})</f>", formula::a1(a, c), formula::a1(b, c)),
    }
}
fn long_month(book: &Book, places: &[Place], r: u32, c: u32) -> bool {
    places.iter().any(|p| {
        let x = book.sheets[p.flat.sheet].get(r, c).map(|x| &x.value);
        let Some(Value::Text(t)) = x else {
            return false;
        };
        let low = t.to_lowercase();
        text::MONTHS.iter().any(|m| m.len() > 4 && low.contains(m))
    })
}
pub(crate) fn title_for(
    v: &Value,
    old: NaiveDate,
    new: NaiveDate,
    kind: Period,
    long: bool,
) -> Option<Value> {
    match v {
        Value::Date(d) if *d == old => Some(Value::Date(new)),
        Value::Date(d)
            if kind == Period::Month
                && (d.year(), d.month()) == (old.year(), old.month())
                && d.day() == last_of_month(old) =>
        {
            Some(Value::Date(new.with_day(last_of_month(new))?))
        }
        Value::Text(t) => {
            let says = readings(t)
                .iter()
                .any(|w| w.m == Some(old.month()) && w.y.is_none_or(|y| y == old.year()));
            let day = matches!(kind, Period::Day)
                && !readings(t)
                    .iter()
                    .any(|w| w.d == Some(old.day()) && w.m.is_some());
            if !says || day {
                return None;
            }
            rename(t, old, new, kind, long)
                .filter(|n| **n != **t)
                .map(Value::text)
        }
        _ => None,
    }
}
/// References to the copied sheet follow the copy; references to the sheet before it now mean the copied one.
fn roll_refs(f: &str, old: &str, name: &str, before: Option<&(String, u32, u32)>) -> String {
    let mut out = String::new();
    for p in formula::parts(f) {
        match p {
            formula::Part::Other(s) => out.push_str(s),
            formula::Part::Ref(prefix, a, b) => {
                let own = crate::grid::sheet_of(prefix);
                let one = |f: &str| {
                    formula::map_refs(f, |_, a, b| {
                        let Some((_, was, is)) = before else {
                            return Some((a, b));
                        };
                        let mv = |mut e: formula::End| {
                            if let Some((r, fixed)) = e.row {
                                if r > *was {
                                    e.row = Some((((r + is).saturating_sub(*was)), fixed));
                                }
                            }
                            e
                        };
                        Some((mv(a), b.map(mv)))
                    })
                };
                let bare = formula::map_refs("A1", |_, _, _| Some((a, b)));
                if prefix.is_empty() {
                    out.push_str(&bare);
                } else if own.eq_ignore_ascii_case(old) {
                    out.push_str(&prefix_of(name));
                    out.push_str(&bare);
                } else if before.is_some_and(|b| b.0.eq_ignore_ascii_case(&own)) {
                    out.push_str(&prefix_of(old));
                    out.push_str(&one(&bare));
                } else {
                    out.push_str(prefix);
                    out.push_str(&bare);
                }
            }
        }
    }
    out
}
/// Formulas inside other XML (charts, rules) that name the copied sheet.
fn rename_refs(x: &str, old: &str, name: &str) -> String {
    let mut out = String::new();
    let mut last = 0;
    let mut s = Scan::new(x);
    while let Some(t) = s.next() {
        if t.kind == Kind::Open && matches!(t.name, "f" | "formula" | "formula1" | "formula2") {
            let from = s.at;
            let text = s.text().into_owned();
            let new = roll_refs(&text, old, name, None);
            if new != text {
                out.push_str(&x[last..from]);
                out.push_str(&escape(&new));
                last = s.at;
            }
        }
    }
    out.push_str(&x[last..]);
    out
}
/// Takes out the element that points at a relation the copy does not have.
fn without_relation(x: &str, id: &str) -> String {
    let hit = Scan::new(x)
        .find(|t| {
            t.kind != Kind::Close
                && crate::xml::attrs(t.attrs)
                    .any(|a| (a.0.ends_with(":id") || a.0.ends_with(":embed")) && a.1 == id)
        })
        .map(|t| {
            (
                t.start,
                t.end,
                t.kind,
                t.name.to_string(),
                x[t.start..t.end].to_string(),
            )
        });
    let Some((a, b, kind, name, tag)) = hit else {
        return x.to_string();
    };
    if name == "pageSetup" {
        let attr = crate::xml::attrs(tag.trim_start_matches(|c| c != ' '))
            .find(|a| a.0.ends_with(":id"))
            .map(|a| a.0.to_string())
            .unwrap_or_default();
        return format!("{}{}{}", &x[..a], with_attr(&tag, &attr, None), &x[b..]);
    }
    let end = if kind == Kind::Empty {
        b
    } else {
        Scan::new(&x[b..])
            .find(|t| t.kind == Kind::Close && t.name == name)
            .map_or(b, |t| b + t.end)
    };
    format!("{}{}", &x[..a], &x[end..])
}
fn with_no(x: &str, attr: &str) -> String {
    let hit = Scan::new(x)
        .find(|t| t.attr(attr).is_some())
        .map(|t| (t.start, t.end));
    match hit {
        Some((a, b)) => format!("{}{}{}", &x[..a], with_attr(&x[a..b], attr, None), &x[b..]),
        None => x.to_string(),
    }
}
/// Whether a sheet could hold a formula about another sheet.
fn mentions(x: &str, sheet: &str) -> bool {
    x.contains(&escape(sheet)) || x.contains(sheet) || x.contains(&sheet.replace('\'', "''"))
}
fn pivot_source(x: &str, sh: &Shift) -> String {
    let hit = Scan::new(x).find(|t| t.name == "worksheetSource").map(|t| {
        (
            t.start,
            t.end,
            t.attr("sheet").map(|s| s.into_owned()),
            t.attr("ref").map(|s| s.into_owned()),
        )
    });
    let Some((a, b, Some(sheet), Some(r))) = hit else {
        return x.to_string();
    };
    if !sheet.eq_ignore_ascii_case(&sh.sheet) {
        return x.to_string();
    }
    let new = formula::parse_range(&r)
        .and_then(|m| sh.area(m, true))
        .map(formula::range);
    match new {
        Some(n) if n != r => format!(
            "{}{}{}",
            &x[..a],
            with_attr(&x[a..b], "ref", Some(&n)),
            &x[b..]
        ),
        _ => x.to_string(),
    }
}
/// Pictures, charts and notes go with the rows or columns under them.
fn anchors(x: &str, sh: &Shift) -> String {
    if sh.n == 0 || (sh.lo != 0) {
        return x.to_string();
    }
    let names: [&str; 2] = if sh.columns {
        ["col", "Column"]
    } else {
        ["row", "Row"]
    };
    let mut out = String::new();
    let mut last = 0;
    let mut s = Scan::new(x);
    while let Some(t) = s.next() {
        if t.kind == Kind::Open && names.contains(&t.name) {
            let from = s.at;
            let text = s.text().into_owned();
            if let Ok(v) = text.trim().parse::<u32>() {
                let new = if v < sh.at {
                    v
                } else {
                    (v as i64 + sh.n).max(sh.at as i64 - 1).max(0) as u32
                };
                if new != v {
                    out.push_str(&x[last..from]);
                    out.push_str(&new.to_string());
                    last = s.at;
                }
            }
        }
    }
    out.push_str(&x[last..]);
    out
}
/// Asks Excel to work out every formula when it opens the file.
fn recalculate(x: &str) -> String {
    let hit = Scan::new(x)
        .find(|t| t.name == "calcPr" && t.kind != Kind::Close)
        .map(|t| (t.start, t.end));
    if let Some((a, b)) = hit {
        return format!(
            "{}{}{}",
            &x[..a],
            with_attr(&x[a..b], "fullCalcOnLoad", Some("1")),
            &x[b..]
        );
    }
    // behind the names, or behind the sheets when there are none
    let after = [
        "definedNames",
        "externalReferences",
        "functionGroups",
        "sheets",
    ];
    let at = after.iter().find_map(|n| {
        Scan::new(x)
            .filter(|t| t.name == *n && t.kind != Kind::Open)
            .last()
    });
    match at {
        Some(t) => {
            let tag = &x[t.start..t.end];
            let p = tag
                .find(t.name)
                .map_or("", |i| &tag[..i])
                .trim_start_matches(['<', '/']);
            format!(
                "{}<{p}calcPr calcId=\"0\" fullCalcOnLoad=\"1\"/>{}",
                &x[..t.end],
                &x[t.end..]
            )
        }
        None => x.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }
    #[test]
    fn names() {
        let m = |s: &str, a, b| rename(s, a, b, Period::Month, false).unwrap_or_default();
        assert_eq!(m("JUL 26", d(2026, 7, 1), d(2026, 8, 1)), "AUG 26");
        assert_eq!(
            m("December-2026", d(2026, 12, 1), d(2027, 1, 1)),
            "January-2027"
        );
        assert_eq!(
            m("Dispatch Jul'26", d(2026, 7, 1), d(2026, 8, 1)),
            "Dispatch Aug'26"
        );
        assert_eq!(m("07-2026", d(2026, 7, 1), d(2026, 8, 1)), "08-2026");
        assert_eq!(
            m("Sales 2026-27 JUL", d(2026, 7, 1), d(2026, 8, 1)),
            "Sales 2026-27 AUG"
        );
        assert_eq!(
            m("01/07/2026 to 31/07/2026", d(2026, 7, 1), d(2026, 9, 1)),
            "01/09/2026 to 30/09/2026"
        );
        let y = |s: &str, a, b| rename(s, a, b, Period::Day, false).unwrap_or_default();
        assert_eq!(y("31-07-26", d(2026, 7, 31), d(2026, 8, 1)), "01-08-26");
        assert_eq!(y("7/7", d(2026, 7, 7), d(2026, 8, 9)), "9/8");
        assert_eq!(
            y("Tue 14 Jul", d(2026, 7, 14), d(2026, 7, 15)),
            "Wed 15 Jul"
        );
        assert_eq!(
            rename(
                "Week 28",
                d(2026, 7, 6),
                d(2026, 7, 13),
                Period::Week,
                false
            )
            .unwrap_or_default(),
            "Week 29"
        );
    }
    #[test]
    fn shifts() {
        let sh = Shift {
            sheet: "Jul".into(),
            columns: false,
            at: 20,
            n: 3,
            grow: 3,
            first: 1,
            lo: 0,
            hi: 16_383,
        };
        assert_eq!(
            sh.formula("SUM(E2:E20)+E21", "Jul", Some((21, 4))),
            "SUM(E2:E23)+E24"
        );
        assert_eq!(
            sh.formula("SUM(E$2:E20)", "Jul", Some((19, 4))),
            "SUM(E$2:E20)"
        );
        assert_eq!(
            sh.formula("C20/SUM(C$2:C$20)", "Jul", Some((19, 4))),
            "C20/SUM(C$2:C$23)"
        );
        assert_eq!(
            sh.formula("Jul!E21+Aug!E21+SUM(Jul!E:E)", "Sum", Some((0, 0))),
            "Jul!E24+Aug!E21+SUM(Jul!E:E)"
        );
        let cut = Shift {
            at: 2,
            n: -5,
            grow: 0,
            ..sh
        };
        assert_eq!(cut.formula("SUM(E2:E7)+E9", "Jul", None), "SUM(E2:E2)+E4");
        assert_eq!(cut.formula("E4", "Jul", None), "#REF!");
    }
}
