//! Finds the lists on one sheet: where the headings are, which rows are records, which are titles, totals and notes.
use crate::text::{self, readings};
use crate::{Book, Raw, Sheet, Style};
use model::Value;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Blank,
    Text,
    Num,
    Date,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Table {
    /// First and last heading row, 0-based; `None` when the list has no headings.
    pub head: Option<(u32, u32)>,
    pub cols: Vec<Col>,
    pub body: Vec<Line>,
    /// Every row looked at below the headings, records or not.
    pub last_seen: u32,
    /// Texts right above the headings, nearest first.
    pub titles: Vec<String>,
    /// Rows of totals: row number.
    pub totals: Vec<u32>,
    /// The only label row, over the first record; whether it names a block, other sheets say.
    pub lone: Option<Value>,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Col {
    pub c: u32,
    /// One value per heading row, merged cells spread out.
    pub levels: Vec<Value>,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Line {
    pub r: u32,
    /// The label row the record stands under.
    pub section: Option<Value>,
}

pub(crate) struct Grid<'a> {
    pub sheet: &'a Sheet,
    styles: &'a [Style],
    /// Any cell of a merged area to the area.
    merged: HashMap<(u32, u32), usize>,
}
impl<'a> Grid<'a> {
    pub fn new(book: &'a Book, sheet: &'a Sheet) -> Self {
        let mut merged = HashMap::new();
        for (i, m) in sheet.merges.iter().enumerate() {
            if (m[2] - m[0] + 1) as u64 * (m[3] - m[1] + 1) as u64 > 20_000 {
                continue;
            }
            for r in m[0]..=m[2] {
                for c in m[1]..=m[3] {
                    merged.insert((r, c), i);
                }
            }
        }
        Grid {
            sheet,
            styles: &book.styles,
            merged,
        }
    }
    pub fn area(&self, r: u32, c: u32) -> Option<[u32; 4]> {
        self.merged.get(&(r, c)).map(|i| self.sheet.merges[*i])
    }
    /// The cell, or the first cell of the merged area it is part of.
    pub fn at(&self, r: u32, c: u32) -> Option<(&'a Raw, u32)> {
        if let Some(x) = self.sheet.get(r, c).filter(|x| x.value != Value::Null) {
            return Some((x, r));
        }
        let m = self.area(r, c)?;
        self.sheet.get(m[0], m[1]).map(|x| (x, m[0]))
    }
    fn style(&self, x: &Raw) -> &'a Style {
        const PLAIN: &Style = &Style {
            format: crate::Format::General,
            bold: false,
            fill: 0,
        };
        self.styles.get(x.style as usize).unwrap_or(PLAIN)
    }
    pub fn class_at(&self, r: u32, c: u32) -> Class {
        self.at(r, c).map_or(Class::Blank, |x| class(&x.0.value))
    }
}
pub(crate) fn class(v: &Value) -> Class {
    match v {
        Value::Null => Class::Blank,
        Value::Text(t) if text::nothing(t) => Class::Blank,
        Value::Text(t) => {
            if t.len() > 40 {
                Class::Text
            } else if text::is_clock(t) || (text::number(t).is_some() && !text::zero_code(t)) {
                Class::Num
            } else if text::full_date(t, false).is_some() {
                Class::Date
            } else {
                Class::Text
            }
        }
        Value::Date(_) | Value::DateTime(_) => Class::Date,
        Value::Bool(_) => Class::Text,
        _ => Class::Num,
    }
}
fn txt(v: &Value) -> String {
    match v {
        Value::Text(t) => t.split_whitespace().collect::<Vec<_>>().join(" "),
        Value::Int(i) => i.to_string(),
        Value::Num(n) => n.to_string(),
        Value::Date(d) => d.format("%d/%m/%Y").to_string(),
        Value::DateTime(d) => d.format("%d/%m/%Y").to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
    }
}
fn label(v: &Value) -> bool {
    matches!(v, Value::Text(t) if t.len() <= 90 && class(v) == Class::Text && t.chars().any(|c| c.is_alphabetic()))
}
/// Text that could stand in a heading but reads as a date or a day.
fn dateish(v: &Value) -> bool {
    match v {
        Value::Date(_) | Value::DateTime(_) => true,
        Value::Text(t) => {
            t.len() <= 40 && readings(t).iter().any(|w| w.d.is_some() || w.m.is_some())
        }
        _ => false,
    }
}

/// What stands in one row between two columns.
#[derive(Default, Debug)]
struct Look {
    labels: usize,
    /// Dates, or numbers that count up: headings of a cross layout or of sizes.
    run: usize,
    /// Anything else.
    data: usize,
    /// Columns with a heading over them, merged areas spread out.
    cover: usize,
    styled: usize,
    colon: bool,
    total: bool,
    counter: bool,
    repeated: usize,
    /// Labels that say a day or month in words: `1-May`.
    days: usize,
}
fn look(g: &Grid, r: u32, c1: u32, c2: u32) -> Look {
    let mut l = Look::default();
    let mut nums: Vec<f64> = vec![];
    let mut places: Vec<u32> = vec![];
    let mut dates = 0;
    let mut seen: Vec<String> = vec![];
    let mut first = true;
    let Some(i) = g.sheet.index.get(&r) else {
        return l;
    };
    for x in g.sheet.rows[*i]
        .cells
        .iter()
        .filter(|x| x.c >= c1 && x.c <= c2)
    {
        if x.value.is_blank() {
            continue;
        }
        let wide = g.area(r, x.c).map_or(1, |m| m[3].min(c2) - m[1] + 1) as usize;
        let st = g.style(x);
        l.styled += (st.bold || st.fill > 0) as usize;
        match &x.value {
            v if label(v) => {
                let t = txt(v);
                l.colon |= t.ends_with(':') || t.ends_with(":-");
                l.total |= first && text::total(&t) > 0;
                let n = text::norm(&t);
                if seen.contains(&n) {
                    l.repeated += 1;
                } else {
                    seen.push(n);
                }
                l.labels += 1;
                l.days += (dateish(v) || text::weekday(&t).is_some()) as usize;
                l.cover += wide;
            }
            v if dateish(v) => {
                dates += 1;
                l.cover += wide;
            }
            v => match v.as_f64().or_else(|| {
                if let Value::Text(t) = v {
                    text::number(t).map(|n| n.0)
                } else {
                    None
                }
            }) {
                Some(n) => {
                    nums.push(n);
                    places.push(x.c);
                    l.cover += wide;
                }
                None => l.data += 1,
            },
        }
        first = false;
    }
    if dates > 0 {
        l.run += dates;
    }
    let up = nums
        .windows(2)
        .all(|w| w[1] > w[0] || w[0] >= 28.0 && w[1] == 1.0)
        && nums.iter().all(|n| n.fract() == 0.0 && *n >= 0.0);
    let step = nums.windows(2).filter(|w| w[1] - w[0] == 1.0).count();
    // the counter of a paper form: (1) (2) (3) under the headings, from the first column on.
    // Numbers that start behind the names, or leave columns free, are days.
    l.counter = l.labels == 0
        && places.first().is_some_and(|c| *c <= c1 + 1)
        && places.windows(2).all(|w| w[1] == w[0] + 1)
        && dates == 0
        && nums.len() >= 3
        && nums[0].abs() == 1.0
        && nums.windows(2).all(|w| (w[1].abs() - w[0].abs()) == 1.0);
    if nums.len() >= 3
        && up
        && (step * 2 >= nums.len() || nums.iter().all(|n| (1990.0..2100.0).contains(n)))
    {
        l.run += nums.len();
    } else {
        l.data += nums.len();
        l.cover = l.cover.saturating_sub(nums.len());
    }
    l
}

/// What most cells of a column are.
#[derive(Clone, Debug)]
struct Profile {
    class: Vec<Class>,
    fill: Vec<f64>,
    styled: Vec<bool>,
    rows: usize,
}
fn profile(g: &Grid, rows: &[u32], c1: u32, c2: u32) -> Profile {
    let mut p = Profile {
        class: vec![],
        fill: vec![],
        styled: vec![],
        rows: rows.len(),
    };
    for c in c1..=c2 {
        let mut n = [0usize; 4];
        let mut st = 0;
        for r in rows {
            if let Some((x, _)) = g.at(*r, c) {
                n[class(&x.value) as usize] += 1;
                let s = g.style(x);
                st += (s.bold || s.fill > 0) as usize;
            }
        }
        let full = n[1] + n[2] + n[3];
        let best = [Class::Text, Class::Num, Class::Date]
            .into_iter()
            .max_by_key(|k| n[*k as usize])
            .unwrap_or(Class::Text);
        p.class.push(if full == 0 {
            Class::Blank
        } else if n[best as usize] * 10 >= full * 6 {
            best
        } else {
            Class::Text
        });
        p.fill.push(full as f64 / rows.len().max(1) as f64);
        p.styled.push(st * 2 > rows.len());
    }
    p
}

/// The next rows with something in them between the columns, not across a gap of more than 3 empty rows.
fn below(g: &Grid, r: u32, c1: u32, c2: u32, n: usize) -> Vec<u32> {
    let start = g.sheet.rows.partition_point(|x| x.r <= r);
    let mut out = vec![];
    let mut last = r;
    // the first heading said again under free rows: the next list
    let first = |r: u32| {
        g.at(r, c1)
            .map(|x| &x.0.value)
            .filter(|v| label(v))
            .map(txt)
    };
    let head = first(r);
    for x in &g.sheet.rows[start..] {
        let again = x.r > last + 1 && head.is_some() && first(x.r) == head;
        if x.r > last + 4 || out.len() >= n || again {
            break;
        }
        let i = x.cells.partition_point(|y| y.c < c1);
        if x.cells[i..]
            .iter()
            .take_while(|y| y.c <= c2)
            .any(|y| !y.value.is_blank())
        {
            out.push(x.r);
            last = x.r;
        }
    }
    out
}
#[derive(Clone, Copy)]
struct Head {
    c1: u32,
    c2: u32,
    top: u32,
    bottom: u32,
}

/// Runs of columns that belong together, seen from row `r`.
fn spans(g: &Grid, r: u32) -> Vec<(u32, u32)> {
    let Some(i) = g.sheet.index.get(&r) else {
        return vec![];
    };
    let mut has: Vec<u32> = vec![];
    for x in g.sheet.rows[*i]
        .cells
        .iter()
        .filter(|x| !x.value.is_blank())
    {
        let m = g.area(r, x.c).unwrap_or([r, x.c, r, x.c]);
        has.extend(m[1]..=m[3].min(m[1] + 400));
    }
    if has.is_empty() {
        return vec![];
    }
    let own: Vec<u32> = has.clone();
    let max = 16384;
    let next = below(g, r, 0, max, 12);
    let mut count: HashMap<u32, usize> = HashMap::new();
    for r in &next {
        for x in &g.sheet.rows[g.sheet.index[r]].cells {
            if !x.value.is_blank() || x.formula.is_some() {
                *count.entry(x.c).or_default() += 1;
            }
        }
    }
    let need = (next.len() as f64 * 0.3).ceil().max(1.0) as usize;
    has.extend(
        count
            .iter()
            .filter(|(_, n)| **n >= need && next.len() >= 2)
            .map(|(c, _)| *c),
    );
    // a second heading line that fills the space between the names of this one
    let (lo, hi) = (
        own.iter().min().copied().unwrap_or(0),
        own.iter().max().copied().unwrap_or(0),
    );
    // the names of the last block reach further than the day over its first column
    let hi = (hi + 1..)
        .take_while(|c| {
            let x = |r: u32| g.sheet.get(r, *c).map(|x| &x.value);
            x(r + 1).is_some_and(label) && x(r).is_none_or(|v| v.is_blank())
        })
        .last()
        .map_or(hi, |c| c + 1);
    let l = look(g, r + 1, lo, hi);
    if l.data == 0 && l.labels >= 4 && l.labels > own.len() / 2 {
        if let Some(k) = g.sheet.index.get(&(r + 1)) {
            let cells = &g.sheet.rows[*k].cells;
            has.extend(
                cells
                    .iter()
                    .filter(|x| x.c > lo && x.c < hi && !x.value.is_blank())
                    .map(|x| x.c),
            );
        }
    }
    // names of groups over a line of headings that reaches further: also over a column that is nearly empty
    let wide = own
        .iter()
        .any(|c| g.area(r, *c).is_some_and(|m| m[3] > m[1]));
    if l.data == 0 && l.labels >= 2 && (wide || own.len() * 2 <= l.labels) {
        let named = |c: &u32| {
            let x = |r: u32| g.sheet.get(r, *c).map(|x| &x.value);
            x(r + 1).is_some_and(label)
                && x(r).is_none_or(|v| v.is_blank())
                && g.area(r, *c).is_none()
        };
        has.extend((0..lo).rev().take_while(named));
        has.extend((hi + 1..).take_while(named));
    }
    has.sort_unstable();
    has.dedup();
    let mut out: Vec<(u32, u32)> = vec![];
    for c in has {
        match out.last_mut() {
            Some(s) if s.1 + 1 == c => s.1 = c,
            _ => out.push((c, c)),
        }
    }
    out.retain(|s| own.iter().any(|c| *c >= s.0 && *c <= s.1));
    out
}
/// Two runs of columns with an empty column between them: one list, or two?
fn together(g: &Grid, r: u32, a: (u32, u32), b: (u32, u32)) -> bool {
    let names = |s: (u32, u32)| {
        (s.0..=s.1)
            .filter_map(|c| g.at(r, c))
            .map(|x| text::norm(&txt(&x.0.value)))
            .collect::<Vec<_>>()
    };
    // the total of the line, behind a free column
    if b.0 == b.1 {
        let rows = below(g, r, b.0, b.1, 40);
        let sums = |r: &&u32| {
            let f = g.sheet.get(**r, b.0).and_then(|x| x.formula.as_ref());
            f.is_some_and(|f| {
                let f = crate::formula::relative(f, **r, b.0);
                f.matches("RC[-").count() >= 2 && !f.contains("R[")
            })
        };
        if rows.len() >= 2 && rows.iter().filter(sums).count() * 10 >= rows.len() * 6 {
            return true;
        }
    }
    let (na, nb) = (names(a), names(b));
    let same = nb.iter().filter(|x| na.contains(x)).count();
    if same > 0 {
        return false;
    }
    // a title of its own over either part
    if let Some(up) = r.checked_sub(1) {
        let own = |s: (u32, u32)| {
            (s.0..=s.1).any(|c| {
                g.sheet.get(up, c).is_some_and(|x| !x.value.is_blank())
                    && g.area(up, c).is_none_or(|m| m[1] >= s.0 && m[3] <= s.1)
            })
        };
        if own(a) && own(b) {
            return false;
        }
    }
    let rows = below(g, r, a.0, b.1, 400);
    let has = |r: u32, s: (u32, u32)| {
        (s.0..=s.1).any(|c| g.at(r, c).is_some_and(|x| !x.0.value.is_blank()))
    };
    let both = rows.iter().filter(|r| has(**r, a) && has(**r, b)).count();
    let known = g
        .sheet
        .known
        .iter()
        .any(|k| k.0[0] == r && k.0[1] <= a.0 && k.0[3] >= b.1);
    known || (rows.len() >= 3 && both * 100 >= rows.len() * 92 && !serial_start(g, &rows, a, b))
}
/// A free column between days or names across: `b` has the headings of the last block of `a` again and no
/// column of its own that says whose or which day's line it is; `a` starts with one.
fn next_block(g: &Grid, r: u32, a: (u32, u32), b: (u32, u32)) -> bool {
    let word = |r: u32, c: u32| {
        g.sheet
            .get(r, c)
            .filter(|x| !x.value.is_blank())
            .map(|x| text::norm(&txt(&x.value)))
            .unwrap_or_default()
    };
    // `01/04 KG`: the day and the measure in one cell
    let day = |c: u32| match g.sheet.get(r, c).map(|x| &x.value) {
        Some(Value::Text(t)) => readings(t)
            .into_iter()
            .find(|w| w.d.is_some() && w.m.is_some() && !w.rest.is_empty()),
        _ => None,
    };
    // the names or days themselves in this row, the measures one or two rows further down
    for down in [0, 1, 2] {
        let line = |s: (u32, u32)| {
            let of = |c: u32| match down {
                0 => day(c).map(|w| w.rest).unwrap_or_default(),
                _ => word(r + down, c),
            };
            let v: Vec<(u32, String)> = (s.0..=s.1).map(|c| (c, of(c))).collect();
            v.into_iter()
                .filter(|x| !x.1.is_empty())
                .collect::<Vec<_>>()
        };
        let (under, over) = (line(b), line(a));
        let n = under.len();
        if n == 0 || under[0].0 != b.0 || over.len() < n {
            continue;
        }
        let last = &over[over.len() - n..];
        let same = last.iter().zip(&under).all(|(x, y)| x.1 == y.1);
        let run = last[n - 1].0 - last[0].0 == under[n - 1].0 - under[0].0;
        if !same || !run || !under.iter().any(|x| x.1.chars().any(|c| c.is_alphabetic())) {
            continue;
        }
        let (x, y) = (word(r, last[0].0), word(r, b.0));
        if y.is_empty() || x == y || g.area(r, b.0).is_some_and(|m| m[2] > r) {
            continue;
        }
        // the first column of the list, with a heading of another kind and values in it
        let key = (a.0..last[0].0).find(|c| {
            let own = |r: u32| {
                let v = g.at(r, *c).filter(|x| !x.0.value.is_blank())?;
                Some(text::norm(&txt(&v.0.value)))
            };
            let h = own(r).or(own(r + down)).unwrap_or_default();
            !h.is_empty() && !under.iter().any(|u| u.1 == h)
        });
        let Some(key) = key else { continue };
        let rows = below(g, r + down, a.0, b.1, 40);
        let full = |c: u32| {
            rows.iter()
                .filter(|r| g.class_at(**r, c) != Class::Blank)
                .count()
        };
        let named = rows.is_empty() || full(key) * 10 >= rows.len() * 6;
        // a second list has names or dates of its own in its first column
        let own = rows.iter().filter(|r| {
            let k = g.class_at(**r, b.0);
            k == Class::Date || k == Class::Text && g.class_at(**r, last[0].0) != Class::Text
        });
        if named && own.count() * 4 <= rows.len() {
            return true;
        }
    }
    false
}
/// Both parts count their own rows.
fn serial_start(g: &Grid, rows: &[u32], a: (u32, u32), b: (u32, u32)) -> bool {
    let counts = |c: u32| {
        rows.iter().take(3).enumerate().all(|(i, r)| {
            g.at(*r, c)
                .is_some_and(|x| x.0.value.as_f64() == Some(i as f64 + 1.0))
        })
    };
    counts(a.0) && counts(b.0)
}

/// Decides whether headings start at row `r` between the columns.
fn head_at(g: &Grid, r: u32, c1: u32, c2: u32, open: Option<&Open>) -> Option<Head> {
    let l = look(g, r, c1, c2);
    let width = (c2 - c1 + 1) as usize;
    let heads = l.labels + l.run;
    let known = g
        .sheet
        .known
        .iter()
        .any(|k| k.0[0] == r && k.0[1] >= c1 && k.0[1] <= c2 && k.0[2] > r);
    if heads == 0 || l.data * 4 > heads || l.counter || (l.total && !known) {
        return None;
    }
    let single = width == 1;
    if heads < 2 && !single && !known {
        return None;
    }
    let after = below(g, r, c1, c2, 60);
    let deep: Vec<u32> = if after.len() > 6 {
        after[3..].to_vec()
    } else if after.len() > 2 {
        after[after.len() / 2..].to_vec()
    } else {
        after.clone()
    };
    let prof = profile(g, &deep, c1, c2);
    let own_style = l.styled * 2 >= heads;
    let body_plain = prof.styled.iter().filter(|s| **s).count() * 2 < width;
    // further heading rows below
    let mut bottom = r;
    let hold = |r: u32| {
        (c1..=c2)
            .filter_map(|c| g.area(r, c))
            .filter(|m| m[0] >= r.saturating_sub(4))
            .map(|m| m[2])
            .max()
            .unwrap_or(r)
    };
    for r2 in r..=r + 4 {
        if r2 > bottom {
            break;
        }
        // cells merged downwards reach into the next heading row; long ones are data
        let m = (c1..=c2)
            .filter_map(|c| g.area(r2, c))
            .filter(|m| m[0] == r2 && m[2] > m[0])
            .map(|m| m[2])
            .max()
            .unwrap_or(r2);
        if m <= r + 5 && r2 == r {
            bottom = bottom.max(m);
        }
    }
    let _ = hold;
    loop {
        let r2 = bottom + 1;
        if r2 > r + 5 || !g.sheet.index.contains_key(&r2) {
            break;
        }
        let x = look(g, r2, c1, c2);
        if x.counter
            && x.run + x.data >= 3
            && (x.run + x.data) * 2 >= width
            && !after
                .iter()
                .filter(|r| **r > r2)
                .take(3)
                .all(|r| g.class_at(*r, c1) == Class::Blank)
        {
            bottom = r2;
            break;
        }
        let names = x.labels + x.run;
        if names == 0 || x.data > 0 || x.total || x.colon {
            break;
        }
        // one word alone is a label over the first records, unless it stands under a group
        let lone = x.labels + x.run < 2
            && !(c1..=c2).any(|c| {
                g.sheet.get(r2, c).is_some()
                    && g.area(bottom, c).is_some_and(|m| m[3] > m[1] && m[2] < r2)
            });
        if lone && width > 1 {
            break;
        }
        // text where the rows below hold numbers or dates
        let mut against = 0;
        let mut fits = 0;
        for c in c1..=c2 {
            let Some(v) = g.sheet.get(r2, c).filter(|v| !v.value.is_blank()) else {
                continue;
            };
            match prof.class[(c - c1) as usize] {
                Class::Num | Class::Date if label(&v.value) => against += 1,
                Class::Num | Class::Date => fits += 1,
                _ => {}
            }
        }
        let grouped = (c1..=c2).any(|c| {
            g.area(bottom, c).is_some_and(|m| {
                m[3] > m[1] && m[2] < r2 && m[1] >= c1 && m[3] - m[1] + 1 < width as u32
            })
        });
        let sub_style = x.styled * 2 >= names && own_style && body_plain;
        let date_above = l.run >= 2 && x.repeated > 0;
        let more = after.last().is_some_and(|a| *a > r2);
        let dates_below = x.run * 2 > names
            && x.run >= 3
            && prof.class.iter().filter(|c| **c == Class::Date).count() == 0
            && dates_only(g, r2, c1, c2);
        let sub = (against > 0 && fits == 0 && deep.iter().any(|r| *r > r2))
            || (sub_style && (more || grouped))
            || (grouped && x.run == 0)
            || (date_above && fits == 0)
            || (dates_below && l.labels > 0 && x.run >= 3);
        if !sub {
            break;
        }
        bottom = r2;
        // merged cells that start here
        if let Some(m) = (c1..=c2)
            .filter_map(|c| g.area(r2, c))
            .filter(|m| m[0] == r2 && m[2] <= r + 5)
            .map(|m| m[2])
            .max()
        {
            bottom = bottom.max(m);
        }
    }
    let body: Vec<u32> = after
        .iter()
        .copied()
        .filter(|r| *r > bottom)
        .take(40)
        .collect();
    let prof = profile(g, &body, c1, c2);
    let mut covered = 0;
    let mut wanted = 0;
    let mut contrast = 0;
    let mut typed = 0;
    for c in c1..=c2 {
        let i = (c - c1) as usize;
        let named = (r..=bottom).any(|r| g.at(r, c).is_some_and(|x| !x.0.value.is_blank()));
        if prof.fill[i] >= 0.3 || (named && body.is_empty()) {
            wanted += 1;
            covered += named as usize;
        }
        if named && matches!(prof.class[i], Class::Num | Class::Date) {
            typed += 1;
            contrast += (r..=bottom).any(|r| {
                g.at(r, c).is_some_and(|x| {
                    label(&x.0.value) || dateish(&x.0.value) && prof.class[i] != Class::Date
                })
            }) as usize;
        }
    }
    let style = own_style && body_plain;
    if covered * 2 < wanted || (l.colon && !known && !style) {
        return None;
    }
    let sure = known || (contrast >= 1 && contrast * 2 >= typed);
    let ok = if let Some(o) = open {
        // inside another list a new heading must stand out
        let clash = (c1..=c2).filter(|c| {
            let k = o.class(*c);
            matches!(k, Class::Num | Class::Date)
                && g.sheet.get(r, *c).is_some_and(|x| label(&x.value))
        });
        let clash = clash.count();
        let typed = (c1..=c2)
            .filter(|c| matches!(o.class(*c), Class::Num | Class::Date))
            .count();
        let gap =
            !g.sheet.index.contains_key(&r.wrapping_sub(1)) || look(g, r - 1, c1, c2).labels <= 1;
        !body.is_empty()
            && ((clash * 2 > typed && clash > 0 && (gap || style || o.same(g, r)))
                || (style && gap && sure)
                || o.same(g, r)
                || known)
    } else if single {
        style && body.len() >= 2 && l.labels == 1
    } else if body.is_empty() {
        style && heads >= 3 && l.data == 0
    } else {
        // two lines at least, or something that marks the line as headings
        l.data == 0 && (sure || style || body.len() >= 2) || sure && style
    };
    // a line of labels and values above the real headings
    if ok && !known && !style {
        let better = after.iter().take(5).any(|r2| {
            let x = look(g, *r2, c1, c2);
            *r2 > bottom && x.data == 0 && x.labels > heads && x.styled * 2 > x.labels
        });
        if better {
            return None;
        }
    }
    ok.then_some(Head {
        c1,
        c2,
        top: r,
        bottom,
    })
}
fn dates_only(g: &Grid, r: u32, c1: u32, c2: u32) -> bool {
    (c1..=c2)
        .filter_map(|c| g.sheet.get(r, c))
        .filter(|x| !x.value.is_blank())
        .all(|x| {
            dateish(&x.value)
                || matches!(x.value, Value::Int(1..=31))
                || matches!(&x.value, Value::Text(t) if text::weekday(t).is_some())
        })
}

/// The first heading row is a line of titles: single cells over a row of group names, or plain over a coloured row.
fn title_row(g: &Grid, h: &Head) -> bool {
    let cells = |r: u32| {
        (h.c1..=h.c2)
            .filter_map(move |c| g.sheet.get(r, c))
            .filter(|x| !x.value.is_blank())
    };
    let (r, next) = (h.top, h.top + 1);
    let l = look(g, r, h.c1, h.c2);
    let width = (h.c2 - h.c1 + 1) as usize;
    if l.run >= 2
        || l.days >= 3
        || l.labels * 2 > width
        || cells(r).any(|x| g.area(r, x.c).is_some_and(|m| m[2] > r))
    {
        return false;
    }
    let single = cells(r).all(|x| g.area(r, x.c).is_none());
    let groups = cells(next).any(|x| g.area(next, x.c).is_some_and(|m| m[3] > m[1]));
    let filled = |r: u32| cells(r).any(|x| g.style(x).fill > 0);
    single && groups || filled(next) && !filled(r)
}

/// Heading rows above the one that was found.
fn climb(g: &Grid, h: &Head, taken: impl Fn(u32) -> bool) -> u32 {
    let mut top = h.top;
    let width = h.c2 - h.c1 + 1;
    while top > 0 && h.bottom - top < 5 {
        let r = top - 1;
        if taken(r) {
            break;
        }
        let Some(i) = g.sheet.index.get(&r) else {
            break;
        };
        let cells: Vec<&Raw> = g.sheet.rows[*i]
            .cells
            .iter()
            .filter(|x| !x.value.is_blank() && x.c >= h.c1 && x.c <= h.c2)
            .collect();
        if cells.is_empty() {
            break;
        }
        let l = look(g, r, h.c1, h.c2);
        if l.data > 0 || l.total || l.colon || l.counter {
            break;
        }
        let wide = |x: &Raw| g.area(r, x.c).map_or(1, |m| m[3] - m[1] + 1);
        // a cell that reaches out of the list, or over most of it from its first column, is a title
        let title = cells.iter().any(|x| {
            g.area(r, x.c).is_some_and(|m| m[1] < h.c1 || m[3] > h.c2)
                || (cells.len() == 1 && x.c == h.c1 && (wide(x) * 2 >= width || wide(x) == 1))
                || wide(x) == width
        });
        if title {
            break;
        }
        let filled = |r: u32| {
            (h.c1..=h.c2)
                .filter_map(|c| g.sheet.get(r, c))
                .any(|x| !x.value.is_blank() && g.style(x).fill > 0)
        };
        if filled(top) && !filled(r) && l.run < 2 && l.days < 3 {
            break;
        }
        let merged = cells.iter().filter(|x| wide(x) > 1).count();
        let groups_below =
            (h.c1..=h.c2).any(|c| g.area(top, c).is_some_and(|m| m[3] > m[1] && m[0] == top));
        let head_styled = look(g, h.top, h.c1, h.c2).styled > 0;
        let run = (l.run >= 2 || l.days >= 3) && dates_only(g, r, h.c1, h.c2);
        let loose = !groups_below
            && l.labels == cells.len()
            && (cells.len() >= 2 || cells[0].c > h.c1)
            && (l.styled == cells.len() && head_styled)
            && cells.iter().all(|x| {
                // a group name stands over a heading and the next column is free for it
                g.at(top, x.c).is_some_and(|y| !y.0.value.is_blank())
            });
        let one_date = l.run >= 1 && merged > 0;
        if !(merged > 0 && (l.labels > 0 || one_date) || run || loose) {
            break;
        }
        top = r;
    }
    top
}

struct Open {
    head: Head,
    /// First and last heading row as written.
    names: [Vec<(u32, String)>; 2],
    class: Vec<Class>,
    rows: Vec<u32>,
}
impl Open {
    fn light(&self) -> Open {
        Open {
            head: self.head,
            names: self.names.clone(),
            class: self.class.clone(),
            rows: vec![],
        }
    }
    fn class(&self, c: u32) -> Class {
        if c < self.head.c1 {
            return Class::Blank;
        }
        self.class
            .get((c - self.head.c1) as usize)
            .copied()
            .unwrap_or(Class::Blank)
    }
    /// The row repeats this list's own headings.
    fn same(&self, g: &Grid, r: u32) -> bool {
        self.names.iter().any(|names| {
            let n = names
                .iter()
                .filter(|(c, t)| {
                    g.sheet
                        .get(r, *c)
                        .is_some_and(|x| text::norm(&txt(&x.value)) == *t)
                })
                .count();
            n >= 2 && n * 10 >= names.len() * 7
        })
    }
}

pub(crate) fn tables(g: &Grid) -> Vec<Table> {
    let mut open: Vec<Open> = vec![];
    let mut done: Vec<Open> = vec![];
    for i in 0..g.sheet.rows.len() {
        let r = g.sheet.rows[i].r;
        let mut ss = spans(g, r);
        // narrow empty columns inside one list
        let mut k = 0;
        while k + 1 < ss.len() {
            let gap = ss[k + 1].0 - ss[k].1;
            if gap <= 5
                && !open.iter().any(|o| r <= o.head.bottom)
                && (next_block(g, r, ss[k], ss[k + 1])
                    || gap <= 2 && together(g, r, ss[k], ss[k + 1]))
            {
                ss[k].1 = ss[k + 1].1;
                ss.remove(k + 1);
            } else {
                k += 1;
            }
        }
        if days_over(g, i, &ss) {
            ss.clear();
        }
        for (c1, c2) in ss {
            let hit: Vec<usize> = (0..open.len())
                .filter(|i| open[*i].head.c1 <= c2 && open[*i].head.c2 >= c1)
                .collect();
            if hit.iter().any(|i| r <= open[*i].head.bottom) {
                continue;
            }
            // rows of an open list are only looked at when they may be a new heading
            let over = hit.first().map(|i| open[*i].light());
            if let Some(o) = &over {
                let l = look(g, r, c1, c2);
                if l.labels + l.run < 2 || l.data > 0 {
                    continue;
                }
                let differs = (c1..=c2).any(|c| {
                    matches!(o.class(c), Class::Num | Class::Date)
                        && g.sheet.get(r, c).is_some_and(|x| label(&x.value))
                }) || l.styled * 2 >= l.labels
                    || o.same(g, r);
                if !differs && !(c1 > o.head.c2 || c2 < o.head.c1) {
                    continue;
                }
            }
            for h in split_repeat(g, r, c1, c2) {
                let Some(mut h) = head_at(g, r, h.0, h.1, over.as_ref()) else {
                    continue;
                };
                while h.top < h.bottom && title_row(g, &h) {
                    h.top += 1;
                }
                // the last day has only its first column under it when it is still empty
                let name =
                    |r: u32, c: u32| g.sheet.get(r, c).map(|x| &x.value).filter(|v| label(v));
                let more = (h.c2 + 1..)
                    .take_while(|c| {
                        let t = name(h.bottom, *c).map(txt);
                        t.is_some()
                            && (h.top..h.bottom)
                                .all(|r| g.sheet.get(r, *c).is_none_or(|x| x.value.is_blank()))
                            && (h.c1..=h.c2)
                                .filter(|k| name(h.bottom, *k).map(txt) == t)
                                .count()
                                > 1
                    })
                    .last();
                if let Some(c) = more.filter(|_| h.top < h.bottom) {
                    h.c2 = c;
                }
                // the columns of the headings themselves may differ from those under a title
                if h.top > r && spans(g, h.top).iter().any(|s| s.0 <= h.c1 && s.1 > h.c2) {
                    continue;
                }
                let blocked = |r: u32| {
                    open.iter().any(|o| {
                        o.head.c1 <= h.c2
                            && o.head.c2 >= h.c1
                            && (o.head.bottom >= r || o.rows.contains(&r) && !lonely(g, r, o))
                    })
                };
                h.top = climb(g, &h, blocked);
                // only the first rows: another list may follow soon
                let body = below(g, h.bottom, h.c1, h.c2, 8);
                let prof = profile(g, &body, h.c1, h.c2);
                let names = [h.top, h.bottom].map(|r| {
                    (h.c1..=h.c2)
                        .filter_map(|c| {
                            g.sheet
                                .get(r, c)
                                .filter(|x| !x.value.is_blank())
                                .map(|x| (c, text::norm(&txt(&x.value))))
                        })
                        .collect()
                });
                let new = Open {
                    names,
                    class: prof.class,
                    rows: vec![],
                    head: h,
                };
                let (shut, keep): (Vec<_>, Vec<_>) = open.drain(..).partition(|o| {
                    o.head.c1 <= new.head.c2 && o.head.c2 >= new.head.c1 && o.head.bottom < r
                });
                done.extend(shut);
                open = keep;
                for o in &mut done {
                    o.rows.retain(|r| {
                        *r < new.head.top || o.head.c1 > new.head.c2 || o.head.c2 < new.head.c1
                    });
                }
                open.push(new);
            }
        }
        for o in &mut open {
            if r > o.head.bottom
                && g.sheet.rows[i]
                    .cells
                    .iter()
                    .any(|x| x.c >= o.head.c1 && x.c <= o.head.c2)
            {
                o.rows.push(r);
            }
        }
    }
    done.append(&mut open);
    done.sort_by_key(|o| (o.head.top, o.head.c1));
    let mut out: Vec<Table> = done.iter().map(|o| clean(g, o)).collect();
    // headings without rows count only when they look like headings and no other list starts right under them
    let empty = |i: usize| {
        let o = &done[i].head;
        let most = out.iter().map(|t| t.body.len()).max().unwrap_or(0);
        // two notes under each other beside a real list
        if out[i].body.len() == 1
            && most >= 5
            && look(g, o.top, o.c1, o.c2).styled == 0
            && o.c2 - o.c1 < 3
        {
            return true;
        }
        out[i].body.is_empty()
            && (look(g, o.top, o.c1, o.c2).styled == 0
                || done.iter().any(|n| {
                    n.head.top > o.bottom
                        && n.head.top <= o.bottom + 6
                        && n.head.c1 <= o.c2
                        && n.head.c2 >= o.c1
                }))
    };
    let drop: Vec<bool> = (0..out.len()).map(empty).collect();
    let mut i = 0;
    out.retain(|_| {
        i += 1;
        !drop[i - 1]
    });
    // lists without headings, only where nothing else was found
    if out.is_empty() {
        out.extend(bare(g));
    }
    titles(g, &mut out);
    out
}
/// Days with free columns between them, over a full row of headings: they join the list from there.
fn days_over(g: &Grid, i: usize, ss: &[(u32, u32)]) -> bool {
    let (Some(a), Some(b)) = (ss.first(), ss.last()) else {
        return false;
    };
    let r = g.sheet.rows[i].r;
    if ss.len() < 3 || !dates_only(g, r, a.0, b.1) {
        return false;
    }
    let over = look(g, r, a.0, b.1);
    let n = over.labels + over.run + over.data;
    g.sheet.rows[i + 1..]
        .iter()
        .take(2)
        .take_while(|x| x.r <= r + 2)
        .any(|x| {
            let l = look(g, x.r, a.0, b.1);
            l.data == 0 && !dates_only(g, x.r, a.0, b.1) && l.labels >= n * 2 - 1
        })
}
/// A row of an open list with nothing but one label in it.
fn lonely(g: &Grid, r: u32, o: &Open) -> bool {
    let l = look(g, r, o.head.c1, o.head.c2);
    l.data == 0 && (l.labels + l.run <= 1 || l.styled == l.labels + l.run)
}
/// `SR NAME QTY SR NAME QTY`: the same headings again, side by side, are several lists.
fn split_repeat(g: &Grid, r: u32, c1: u32, c2: u32) -> Vec<(u32, u32)> {
    let names: Vec<String> = (c1..=c2)
        .map(|c| {
            g.sheet
                .get(r, c)
                .map_or(String::new(), |x| text::norm(&txt(&x.value)))
        })
        .collect();
    let n = names.len();
    let above = |c: u32| r > 0 && g.at(r - 1, c).is_some_and(|x| !x.0.value.is_blank());
    for w in 2..=n / 2 {
        if n.is_multiple_of(w)
            && names[0..w].iter().all(|x| !x.is_empty())
            && (w..n).all(|i| names[i] == names[i - w])
            && !(c1..=c2).any(above)
        {
            return (0..n / w)
                .map(|k| (c1 + (k * w) as u32, c1 + ((k + 1) * w) as u32 - 1))
                .collect();
        }
    }
    vec![(c1, c2)]
}

fn columns(g: &Grid, h: &Head) -> Vec<Col> {
    let rows: Vec<u32> = (h.top..=h.bottom)
        .filter(|r| !look(g, *r, h.c1, h.c2).counter)
        .collect();
    let mut cols: Vec<Col> = (h.c1..=h.c2)
        .map(|c| Col {
            c,
            levels: rows
                .iter()
                .map(|r| g.at(*r, c).map_or(Value::Null, |x| clean_label(&x.0.value)))
                .collect(),
        })
        .collect();
    // a group name written once, without merging, reaches over the free cells to its right
    // (the lowest row first: a day over its weekday over the headings)
    for k in (0..rows.len().saturating_sub(1)).rev() {
        let mut carry: Option<Value> = None;
        for (i, col) in (h.c1..=h.c2).enumerate() {
            let under = !cols[i].levels[k + 1].is_blank()
                && g.area(rows[k], col).is_none_or(|m| m[2] < rows[k + 1]);
            if !cols[i].levels[k].is_blank() {
                let lone = under
                    && g.area(rows[k], col).is_none()
                    && g.sheet.get(rows[k + 1], col).is_some();
                carry = lone.then(|| cols[i].levels[k].clone());
            } else if under && (0..k).all(|j| cols[i].levels[j].is_blank()) {
                if let Some(v) = &carry {
                    cols[i].levels[k] = v.clone();
                }
            } else {
                carry = None;
            }
        }
    }
    cols
}
fn clean_label(v: &Value) -> Value {
    match v {
        Value::Text(_) => Value::text(txt(v).trim_end_matches(':').trim()),
        v => v.clone(),
    }
}

/// Position of the first column of a run of days, when the headings hold one.
pub(crate) fn days_from(cols: &[Col]) -> Option<usize> {
    let day = |v: &Value| match v {
        Value::Date(_) | Value::DateTime(_) => true,
        Value::Int(n) => (1..=31).contains(n),
        Value::Text(t) => text::readings(t).iter().any(|w| w.d.is_some()),
        _ => false,
    };
    let at: Vec<usize> = (0..cols.len())
        .filter(|j| cols[*j].levels.iter().any(day))
        .collect();
    (at.len() >= 5 && at[0] > 0 && at[at.len() - 1] - at[0] < at.len() + 4).then(|| at[0])
}
fn clean(g: &Grid, o: &Open) -> Table {
    let mut cols = columns(g, &o.head);
    let mut t = Table {
        head: Some((o.head.top, o.head.bottom)),
        last_seen: o.rows.last().copied().unwrap_or(o.head.bottom),
        ..Default::default()
    };
    let kinds = records(g, &o.rows, &cols, Some(o));
    for (r, k) in o.rows.iter().zip(&kinds) {
        match k {
            Kind::Record(s) => t.body.push(Line {
                r: *r,
                section: s.clone(),
            }),
            Kind::Total => t.totals.push(*r),
            _ => {}
        }
    }
    let first = kinds.iter().position(|k| matches!(k, Kind::Record(_)));
    let labels: Vec<(usize, &Value)> = kinds
        .iter()
        .enumerate()
        .filter_map(|(i, k)| match k {
            Kind::Label(v) => Some((i, v)),
            _ => None,
        })
        .collect();
    if let (Some(first), [(at, v)]) = (first, labels.as_slice()) {
        t.lone = (*at < first).then(|| (*v).clone());
    }
    // columns without a heading and without data are only space
    let used = |c: &Col| {
        t.body
            .iter()
            .filter(|l| g.sheet.get(l.r, c.c).is_some_and(|x| !x.value.is_blank()))
            .count()
    };
    cols.retain(|c| {
        c.levels.iter().any(|l| !l.is_blank()) || used(c) * 10 >= t.body.len().max(1) * 2
    });
    t.cols = cols;
    t
}
#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Record(Option<Value>),
    Total,
    Label(Value),
    Other,
}
/// `Date:` or `Party:` in one cell and its value in the next, as one text.
fn pair(g: &Grid, r: u32, cols: &[Col]) -> Option<Value> {
    let mut cells = cols
        .iter()
        .filter_map(|c| g.sheet.get(r, c.c))
        .filter(|x| !x.value.is_blank());
    let (a, b) = (cells.next()?, cells.next()?);
    let word = txt(&a.value);
    let word = word.trim_end_matches([':', '-', ' ']);
    let plain = word.len() >= 2 && word.chars().all(|c| c.is_alphabetic() || " ./".contains(c));
    let says = txt(&a.value).contains(':')
        || matches!(word.to_lowercase().as_str(), "date" | "dated" | "dt")
            && class(&b.value) == Class::Date;
    (plain && says && b.formula.is_none() && class(&b.value) != Class::Num)
        .then(|| Value::text(format!("{word}: {}", txt(&b.value))))
}
/// Says for every row whether it is a record, a total, a label or something else.
fn records(g: &Grid, rows: &[u32], cols: &[Col], open: Option<&Open>) -> Vec<Kind> {
    let w = cols.len();
    let n = rows.len();
    let lead = days_from(cols);
    // what stands in the cells: typed by hand, by formula, or nothing
    let mut typed = vec![false; n * w];
    let mut full = vec![false; n * w];
    let mut kind = vec![None; n];
    for (i, r) in rows.iter().enumerate() {
        let mut one: Option<&Raw> = None;
        let mut count = 0;
        let mut sums = 0;
        let mut forms = 0;
        let mut said = 0;
        for (j, col) in cols.iter().enumerate() {
            // a sum whose result was not stored is a sum all the same
            let bare = g.sheet.get(*r, col.c).filter(|x| x.value.is_blank());
            if let Some(f) = bare.and_then(|x| x.formula.as_ref()) {
                let sum = adds_up(f, *r, col.c) as usize;
                forms += sum;
                sums += sum;
            }
            let Some((x, own)) = g.at(*r, col.c) else {
                continue;
            };
            if class(&x.value) == Class::Blank {
                continue;
            }
            let k = i * w + j;
            let empty_result = x.formula.is_some() && x.value.as_f64() == Some(0.0);
            full[k] = !empty_result;
            typed[k] = x.formula.is_none();
            if own == *r && g.sheet.get(*r, col.c).is_some_and(|y| std::ptr::eq(x, y)) {
                count += 1;
                one = Some(x);
                if let Some(f) = &x.formula {
                    forms += 1;
                    sums += adds_up(f, *r, col.c) as usize;
                }
                if let Value::Text(t) = &x.value {
                    said = said.max(text::total(t));
                }
            }
        }
        let numbers = (0..w)
            .filter(|j| full[i * w + j] && g.class_at(*r, cols[*j].c) == Class::Num)
            .count();
        // a word over several merged cells is one word
        let words = (0..w)
            .filter(|j| full[i * w + j] && g.class_at(*r, cols[*j].c) != Class::Num)
            .filter(|j| g.area(*r, cols[*j].c).is_none_or(|m| m[1] == cols[*j].c));
        let texts = words.count().min(w - numbers);
        kind[i] = if count == 0 && sums == 0 {
            Some(Kind::Other)
        } else if sums > 0 && (sums * 2 >= forms || said > 0) && texts <= 2 {
            Some(Kind::Total)
        } else if said == 2 && texts <= 2 {
            Some(Kind::Total)
        } else if open.is_some_and(|o| o.same(g, *r)) {
            Some(Kind::Other)
        } else if let Some(v) = pair(g, *r, cols).filter(|_| count == 2 && w >= 4) {
            Some(Kind::Label(v))
        } else if count == 1 && w >= 3 {
            let x = one.map(|x| x.value.clone()).unwrap_or_default();
            let plain = |c: &Col| {
                g.sheet.get(*r, c.c).is_some_and(|x| !x.value.is_blank())
                    && g.area(*r, c.c).is_none()
                    && g.sheet
                        .get(*r, c.c)
                        .and_then(|x| g.styles.get(x.style as usize))
                        .is_none_or(|s| !s.bold && s.fill == 0)
            };
            if said > 0 {
                Some(Kind::Total)
            } else if lead.is_some_and(|n| cols[..n].iter().any(plain)) {
                // a worker without a figure so far
                None
            } else if label(&x) || matches!(class(&x), Class::Date) {
                Some(Kind::Label(clean_label(&x)))
            } else {
                None
            }
        } else {
            None
        };
    }
    // a column that only counts the rows says nothing about them
    let live: Vec<usize> = (0..n).filter(|i| kind[*i].is_none()).collect();
    let serial: Vec<bool> = (0..w)
        .map(|j| {
            let v: Vec<f64> = live
                .iter()
                .filter_map(|i| g.at(rows[*i], cols[j].c).and_then(|x| x.0.value.as_f64()))
                .collect();
            v.len() >= 3
                && v.len() * 10 >= live.len() * 6
                && v.windows(2).filter(|p| p[1] - p[0] == 1.0).count() * 10 >= (v.len() - 1) * 8
        })
        .collect();
    let content = |i: usize| {
        (0..w)
            .filter(|j| !serial[*j] && typed[i * w + j] && full[i * w + j])
            .count()
    };
    let any_typed = live.iter().any(|i| content(*i) > 0);
    let live: Vec<usize> = live
        .into_iter()
        .filter(|i| {
            if any_typed {
                content(*i) > 0
            } else {
                (0..w).any(|j| full[i * w + j])
            }
        })
        .collect();
    let mut shares: Vec<f64> = (0..w)
        .map(|j| {
            let f = live.iter().filter(|i| full[**i * w + j]).count();
            f as f64 / live.len().max(1) as f64
        })
        .collect();
    for (j, s) in shares.iter_mut().enumerate() {
        if serial[j] {
            *s = 0.0;
        }
    }
    let form_col: Vec<bool> = (0..w)
        .map(|j| {
            live.iter()
                .filter(|i| full[**i * w + j] && !typed[**i * w + j])
                .count()
                * 2
                > live.len()
        })
        .collect();
    let mut keys: Vec<usize> = (0..w)
        .filter(|j| shares[*j] >= 0.8 && (!form_col[*j] || !any_typed))
        .collect();
    if keys.is_empty() {
        let top = shares.iter().cloned().fold(0.0, f64::max);
        keys = (0..w)
            .filter(|j| top > 0.0 && shares[*j] >= top * 0.8)
            .collect();
    }
    let main: Vec<Class> = (0..w)
        .map(|j| {
            let mut c = [0usize; 4];
            for i in &live {
                c[g.class_at(rows[*i], cols[j].c) as usize] += 1;
            }
            let full = c[1] + c[2] + c[3];
            [Class::Text, Class::Num, Class::Date]
                .into_iter()
                .find(|k| c[*k as usize] * 10 >= full * 8 && full > 0)
                .unwrap_or(Class::Blank)
        })
        .collect();
    let mut after_total = false;
    let mut sums = vec![0.0f64; w];
    let mut out: Vec<Kind> = vec![Kind::Other; n];
    let mut prev = open.map_or(0, |o| o.head.bottom);
    let mut far = false;
    for i in 0..n {
        let r = rows[i];
        let gap = r > prev + 1;
        if r > prev + 15 && !out.iter().all(|k| *k == Kind::Other) && r - prev > 40 {
            far = true;
        }
        prev = r;
        if let Some(k) = &kind[i] {
            after_total |= *k == Kind::Total;
            if *k == Kind::Total {
                sums = vec![0.0; w];
            }
            out[i] = k.clone();
            continue;
        }
        let _ = gap;
        if !live.contains_sorted(i) {
            continue;
        }
        let hit = keys.iter().filter(|j| full[i * w + **j]).count();
        let fit = keys
            .iter()
            .filter(|j| {
                full[i * w + **j]
                    && (main[**j] == Class::Blank
                        || main[**j] == Class::Text
                        || g.class_at(r, cols[**j].c) == main[**j])
            })
            .count();
        let wrong = hit - fit;
        let filled = (0..w).filter(|j| full[i * w + j] && !serial[*j]).count();
        let usual = keys.len().max(1);
        let mut rec = hit * 2 >= usual && wrong * 2 <= hit.max(1) && hit > 0;
        if keys.is_empty() {
            rec = filled > 0;
        }
        // a new worker or order: named, with most days still blank
        let lead_keys = |j: &&usize| lead.is_none_or(|n| **j < n);
        let named = keys
            .iter()
            .filter(lead_keys)
            .filter(|j| matches!(main[**j], Class::Text | Class::Date))
            .count();
        let said = keys
            .iter()
            .filter(lead_keys)
            .filter(|j| {
                matches!(main[**j], Class::Text | Class::Date)
                    && full[i * w + **j]
                    && g.class_at(r, cols[**j].c) == main[**j]
            })
            .count();
        // the next day under a week's total, with a figure for one name only
        let next_day = || {
            let day =
                |i: usize, j: usize| g.at(rows[i], cols[j].c).and_then(|x| x.0.value.as_date());
            let last = |j: usize| (0..i).rev().find_map(|k| day(k, j));
            let mut of = keys.iter().filter(|j| main[**j] == Class::Date);
            of.any(|j| day(i, *j).zip(last(*j)).is_some_and(|(a, b)| a > b))
        };
        if !rec
            && !gap
            && (!after_total || next_day())
            && named > 0
            && if lead.is_some() {
                said * 2 >= named
            } else {
                said == named && filled >= 2 && usual > named * 3
            }
        {
            rec = true;
        }
        if (after_total && gap || far) && fit * 10 < usual * 8 {
            rec = false;
        }
        // group names over the headings of the next block
        let mut own = cols
            .iter()
            .filter_map(|c| g.sheet.get(r, c.c))
            .filter(|x| !x.value.is_blank());
        let wide = |x: &Raw| g.area(r, x.c).is_some_and(|m| m[3] > m[1]);
        if after_total && own.all(|x| label(&x.value) && wide(x)) {
            rec = false;
        }
        // a line that adds up the lines above it, with or without a word
        let word = (0..w)
            .filter_map(|j| g.sheet.get(r, cols[j].c))
            .filter_map(|x| {
                if let Value::Text(t) = &x.value {
                    Some(text::total(t))
                } else {
                    None
                }
            })
            .max()
            .unwrap_or(0);
        let nums: Vec<usize> = (0..w)
            .filter(|j| {
                full[i * w + j]
                    && !serial[*j]
                    && main[*j] == Class::Num
                    && g.class_at(r, cols[*j].c) == Class::Num
            })
            .collect();
        let equal = nums
            .iter()
            .filter(|j| {
                g.at(r, cols[**j].c)
                    .and_then(|x| x.0.value.as_f64())
                    .is_some_and(|v| v != 0.0 && (v - sums[**j]).abs() <= 0.011 + v.abs() * 1e-9)
            })
            .count();
        let since = out[..i]
            .iter()
            .rev()
            .take_while(|k| matches!(k, Kind::Record(_)))
            .count();
        let texts = (0..w)
            .filter(|j| full[i * w + j] && main[*j] != Class::Num)
            .count();
        let textual = (0..w)
            .filter(|j| shares[*j] >= 0.8 && main[*j] != Class::Num)
            .count();
        if since >= 2
            && equal > 0
            && equal * 2 >= nums.len()
            && (word > 0 || texts * 2 <= textual && textual > 0 || texts == 0)
            || word > 0 && (texts * 2 <= textual && textual >= 2 || !rec)
        {
            out[i] = Kind::Total;
            after_total = true;
            sums = vec![0.0; w];
            continue;
        }
        if rec {
            out[i] = Kind::Record(None);
            if !gap {
                after_total = false;
            }
            for (j, s) in sums.iter_mut().enumerate() {
                *s += g
                    .at(r, cols[j].c)
                    .and_then(|x| x.0.value.as_f64())
                    .unwrap_or(0.0);
            }
        } else if filled == 1 {
            let v = (0..w)
                .find(|j| full[i * w + j] && !serial[*j])
                .and_then(|j| g.at(r, cols[j].c))
                .map(|x| x.0.value.clone())
                .unwrap_or_default();
            if label(&v) || class(&v) == Class::Date {
                out[i] = Kind::Label(clean_label(&v));
            }
        }
    }
    sections(&mut out);
    out
}
trait Sorted {
    fn contains_sorted(&self, i: usize) -> bool;
}
impl Sorted for Vec<usize> {
    fn contains_sorted(&self, i: usize) -> bool {
        self.binary_search(&i).is_ok()
    }
}
/// Label rows with records under them, from the first record on, name a part of the list.
fn sections(k: &mut [Kind]) {
    let Some(first) = k.iter().position(|x| matches!(x, Kind::Record(_))) else {
        return;
    };
    if !k[..first].iter().any(|x| matches!(x, Kind::Label(_))) {
        return;
    }
    let mut heads = 0;
    let mut label = false;
    for x in k.iter() {
        match x {
            Kind::Label(_) => label = true,
            Kind::Record(_) => {
                heads += label as usize;
                label = false;
            }
            _ => {}
        }
    }
    // one part so far: only when its line plainly says a day or whose rows they are
    let one = |v: &Value| {
        let m = crate::blocks::mark(v, &crate::cross::Ctx::default());
        m.day.is_some() || m.span.is_some() || m.word.is_some()
    };
    if heads < 2 && !(heads == 1 && k.iter().any(|x| matches!(x, Kind::Label(v) if one(v)))) {
        return;
    }
    let mut now = None;
    for x in k.iter_mut() {
        match x {
            Kind::Label(v) => now = Some(v.clone()),
            Kind::Record(s) => *s = now.clone(),
            _ => {}
        }
    }
}
/// `SUM(D2:D40)` or `D5+D9+D14` under column D.
fn adds_up(f: &str, r: u32, c: u32) -> bool {
    let up = f.trim_start_matches('+').to_ascii_uppercase();
    let refs: Vec<_> = crate::formula::parts(&up)
        .into_iter()
        .filter_map(|p| {
            if let crate::formula::Part::Ref("", a, b) = p {
                Some((a, b))
            } else {
                None
            }
        })
        .collect();
    if refs.is_empty() {
        return false;
    }
    let own = |a: &crate::formula::End| {
        a.col.is_some_and(|x| x.0 == c) && a.row.is_some_and(|x| x.0 != r)
    };
    if up.starts_with("SUM(")
        || up.starts_with("SUBTOTAL(")
        || up.starts_with("SUMIF(")
        || up.starts_with("AGGREGATE(")
        || up.starts_with("COUNT")
        || up.starts_with("AVERAGE(")
    {
        return refs.iter().any(|(a, b)| {
            own(a)
                && b.is_some_and(|b| {
                    own(&b)
                        && (b.row.map(|x| x.0) > a.row.map(|x| x.0)
                            || refs.len() > 1
                            // one record so far
                            || a.row.is_some_and(|x| x.0 < r))
                })
        });
    }
    refs.len() >= 2
        && refs.iter().all(|(a, b)| own(a) && b.is_none())
        && !up.contains('-')
        && !up.contains('*')
}

/// A block of plain rows without any headings.
fn bare(g: &Grid) -> Option<Table> {
    let rows: Vec<u32> = g.sheet.rows.iter().map(|r| r.r).collect();
    if rows.len() < 5 {
        return None;
    }
    let c1 = g
        .sheet
        .rows
        .iter()
        .filter_map(|r| r.cells.first())
        .map(|c| c.c)
        .min()?;
    let c2 = g
        .sheet
        .rows
        .iter()
        .filter_map(|r| r.cells.last())
        .map(|c| c.c)
        .max()?
        .min(c1 + 200);
    let p = profile(g, &rows, c1, c2);
    let cols: Vec<Col> = (c1..=c2)
        .filter(|c| p.fill[(*c - c1) as usize] >= 0.5)
        .map(|c| Col { c, levels: vec![] })
        .collect();
    if cols.len() < 2 || p.rows < 5 {
        return None;
    }
    let mut t = Table {
        last_seen: *rows.last()?,
        ..Default::default()
    };
    for (r, k) in rows.iter().zip(records(g, &rows, &cols, None)) {
        if let Kind::Record(section) = k {
            t.body.push(Line { r: *r, section });
        }
    }
    t.cols = cols;
    (t.body.len() >= 5).then_some(t)
}

/// Texts above each list that belong to no other list.
fn titles(g: &Grid, all: &mut [Table]) {
    let mut busy: Vec<(u32, u32, u32)> = vec![];
    for t in all.iter() {
        let (Some(a), Some(b)) = (t.cols.first(), t.cols.last()) else {
            continue;
        };
        if let Some(h) = t.head {
            busy.extend((h.0..=h.1).map(|r| (r, a.c, b.c)));
        }
        busy.extend(t.body.iter().map(|l| (l.r, a.c, b.c)));
        busy.extend(t.totals.iter().map(|r| (*r, a.c, b.c)));
    }
    busy.sort_unstable();
    let ranges: Vec<Option<(u32, u32, u32)>> = all
        .iter()
        .map(|t| {
            Some((
                t.head.map(|h| h.0).or(t.body.first().map(|l| l.r))?,
                t.cols.first()?.c,
                t.cols.last()?.c,
            ))
        })
        .collect();
    for i in 0..all.len() {
        let Some((top, c1, c2)) = ranges[i] else {
            continue;
        };
        let mut found = vec![];
        for r in (top.saturating_sub(8)..top).rev() {
            let k = busy.partition_point(|b| b.0 < r);
            if busy[k..]
                .iter()
                .take_while(|b| b.0 == r)
                .any(|b| b.1 <= c2 && b.2 >= c1)
            {
                break;
            }
            let Some(ix) = g.sheet.index.get(&r) else {
                continue;
            };
            let mut line = vec![];
            for x in &g.sheet.rows[*ix].cells {
                let m = g.area(r, x.c).unwrap_or([r, x.c, r, x.c]);
                // a title over a neighbour list belongs to that list
                let theirs = ranges.iter().enumerate().any(|(j, o)| {
                    j != i
                        && o.is_some_and(|o| o.0 >= r && x.c >= o.1 && x.c <= o.2)
                        && !(m[1] <= c2 && m[3] >= c1)
                });
                let inside = busy[k..]
                    .iter()
                    .take_while(|b| b.0 == r)
                    .any(|b| b.1 <= x.c && b.2 >= x.c);
                if !x.value.is_blank() && !theirs && !inside {
                    line.push(txt(&x.value));
                }
            }
            // a row of days or numbers is no title
            if !line.is_empty() && Some(look(g, r, c1, c2)).is_some_and(|l| l.run < 3 && l.days < 3)
            {
                found.push(line.join(" "));
            }
        }
        all[i].titles = found;
    }
}
