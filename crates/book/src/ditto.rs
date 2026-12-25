//! `"`, `do`, `-do-`, `same`: marks clerks write for the value above. The value is put in their place, the mark is remembered.
use crate::detect::{tables, Grid};
use crate::{text, Book, Sheet};
use chrono::NaiveDate;
use model::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Words for "the same as above", without the signs around them.
const WORDS: [&str; 44] = [
    "do",
    "ditto",
    "dito",
    "dto",
    "same",
    "same as above",
    "same above",
    "as above",
    "above",
    "idem",
    "ídem",
    "ibid",
    "mismo",
    "el mismo",
    "lo mismo",
    "igual",
    "o mesmo",
    "gleich",
    "wie oben",
    "siehe oben",
    "come sopra",
    "sda",
    "sama",
    "kama juu",
    "hapo juu",
    "pareho",
    "wahi",
    "vahi",
    "vahee",
    "upar mujab",
    "upar jaisa",
    "वही",
    "वहीं",
    "यथोपरि",
    "तदैव",
    "उपरोक्त",
    "ऊपर जैसा",
    "ઉપર મુજબ",
    "ઉપર પ્રમાણે",
    "તે જ",
    "वरीलप्रमाणे",
    "то же",
    "同上",
    "ایضا",
];
/// Those that can also be an answer.
const ANSWERS: [&str; 3] = ["same", "above", "igual"];
/// Words that say something of their own, however often they repeat.
const OTHER: [&str; 26] = [
    "pending",
    "cancelled",
    "canceled",
    "cancel",
    "done",
    "paid",
    "unpaid",
    "hold",
    "absent",
    "leave",
    "off",
    "holiday",
    "closed",
    "void",
    "open",
    "yes",
    "no",
    "tbd",
    "late",
    "due",
    "advance",
    "return",
    "returned",
    "cash",
    "ok",
    "today",
];

fn quotes(t: &str) -> bool {
    let strong = |c: char| "\"“”„‟″〃".contains(c);
    let half = |c: char| "'’‘`´,′".contains(c);
    let rest = |c: char| "-–—.~ ".contains(c);
    t.chars().all(|c| strong(c) || half(c) || rest(c))
        && (t.chars().any(strong) || t.chars().filter(|c| half(*c)).count() >= 2)
}
/// The mark without the signs around it.
fn plain(t: &str) -> String {
    let sign = |c: char| c.is_whitespace() || "-–—.~\"'“”‘’()=*".contains(c);
    t.trim_matches(sign).to_lowercase()
}
fn is_mark(t: &str, local: &BTreeSet<String>) -> bool {
    if t.len() > 40 {
        return false;
    }
    if quotes(t.trim()) {
        return true;
    }
    let w = plain(t);
    !w.is_empty() && (WORDS.contains(&w.as_str()) || local.contains(&w))
}

struct Column<'a> {
    c: u32,
    cells: BTreeMap<u32, &'a Value>,
}
fn columns(s: &Sheet) -> Vec<Column<'_>> {
    let mut all: BTreeMap<u32, BTreeMap<u32, &Value>> = BTreeMap::new();
    for r in &s.rows {
        for x in r.cells.iter().filter(|x| !x.value.is_blank()) {
            all.entry(x.c).or_default().insert(r.r, &x.value);
        }
    }
    let cells = |(c, cells)| Column { c, cells };
    all.into_iter().map(cells).collect()
}
fn as_text(v: &Value) -> Option<&str> {
    match v {
        Value::Text(t) => Some(t),
        _ => None,
    }
}
/// Where the lists of a sheet are: rows of headings, first and last column.
fn heads(book: &Book, s: &Sheet) -> Vec<(u32, u32, u32, u32)> {
    let all = tables(&Grid::new(book, s));
    all.iter()
        .filter_map(|t| {
            let (a, b) = (t.cols.first()?.c, t.cols.last()?.c);
            let h = t.head?;
            Some((h.0, h.1, a, b))
        })
        .collect()
}
/// Words of the office itself: in a column of days that only go up, a word that fills the days that would repeat.
fn local(s: &Sheet) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let all = columns(s);
    for col in &all {
        let dates: Vec<(u32, NaiveDate)> = col
            .cells
            .iter()
            .filter_map(|(r, v)| Some((*r, v.as_date()?)))
            .collect();
        let up = dates.windows(2).all(|w| w[0].1 < w[1].1);
        if dates.len() < 3 || !up {
            continue;
        }
        let mut words: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        for (r, t) in col.cells.range(dates[0].0..) {
            if let Some(t) = as_text(t) {
                words.entry(plain(t)).or_default().push(*r);
            }
        }
        let only = words.len() == 1;
        for (w, rows) in words {
            let short = (1..=12).contains(&w.chars().count()) && w.chars().all(char::is_alphabetic);
            let known = WORDS.contains(&w.as_str()) || OTHER.contains(&w.as_str());
            if !only || !short || known || text::nothing(&w) || rows.len() < 4 {
                continue;
            }
            // it stands for a text or number of another column too, on a line that says more than that
            let twice = all.iter().filter(|o| o.c != col.c).any(|o| {
                let own = |r: &&u32| {
                    let v = o.cells.get(*r).and_then(|v| as_text(v));
                    v.is_some_and(|t| plain(t) == w)
                };
                rows.iter().filter(own).count() >= 2
            });
            let says_more = rows.iter().all(|r| {
                all.iter().any(|o| {
                    let v = o.cells.get(r);
                    v.is_some_and(|v| as_text(v).is_none_or(|t| plain(t) != w))
                })
            });
            if twice && says_more {
                out.insert(w);
            }
        }
    }
    out
}

/// Every mark of a sheet that plainly stands for the value above, with that value. `sure`: words that are marks on
/// another sheet or in another column of the workbook.
fn found(
    book: &Book,
    s: &Sheet,
    words: &BTreeSet<String>,
    sure: &BTreeSet<String>,
) -> Vec<(u32, u32, Value)> {
    let marked = |v: &Value| as_text(v).is_some_and(|t| is_mark(t, words));
    let columns = columns(s);
    if !columns.iter().any(|c| c.cells.values().any(|v| marked(v))) {
        return vec![];
    }
    let heads = heads(book, s);
    let mut width: HashMap<u32, usize> = HashMap::new();
    for c in &columns {
        for r in c.cells.keys() {
            *width.entry(*r).or_default() += 1;
        }
    }
    let sums = |r: u32| {
        let mut row = columns.iter().filter_map(|c| c.cells.get(&r));
        row.any(|v| as_text(v).is_some_and(|t| text::total(t) > 0))
    };
    let mut out = vec![];
    for col in &columns {
        let mut over: Vec<(u32, u32)> = heads
            .iter()
            .filter(|h| h.2 <= col.c && col.c <= h.3)
            .map(|h| (h.0, h.1))
            .collect();
        over.sort_unstable();
        if over.is_empty() {
            // no headings known: the first cell may be one
            over.extend(col.cells.keys().next().map(|r| (*r, *r)));
        }
        for (k, (top, bottom)) in over.iter().enumerate() {
            let end = over.get(k + 1).map_or(u32::MAX, |h| h.0);
            let list: Vec<(u32, &Value)> = col
                .cells
                .range(bottom + 1..end.max(bottom + 1))
                .map(|(r, v)| (*r, *v))
                .collect();
            let is_head = |v: &Value| {
                let heading = col.cells.range(*top..=*bottom);
                as_text(v).is_some() && heading.into_iter().any(|h| *h.1 == v)
            };
            let marks = list.iter().filter(|x| marked(x.1)).count();
            if marks == 0 || marks == list.len() || marked(list[0].1) {
                continue;
            }
            // a word that is one of a set of short words, such as days of the week, is a value
            let others: Vec<&str> = list
                .iter()
                .filter(|x| !marked(x.1))
                .filter_map(|x| as_text(x.1))
                .collect();
            let distinct: BTreeSet<&str> = others.iter().copied().collect();
            let mark = list.iter().find(|x| marked(x.1)).and_then(|x| as_text(x.1));
            let bare =
                mark.is_some_and(|t| !quotes(t.trim()) && plain(t) == t.trim().to_lowercase());
            let len = mark.map_or(0, |t| t.trim().chars().count());
            let same = others.iter().filter(|t| t.trim().chars().count() == len);
            if bare && distinct.len() >= 3 && same.count() * 10 >= others.len() * 8 {
                continue;
            }
            // `same` among two other words is an answer
            let word = mark.map(plain).unwrap_or_default();
            let answer = ANSWERS.contains(&word.as_str());
            if bare && answer && !sure.contains(&word) && (1..3).contains(&distinct.len()) {
                continue;
            }
            // the first line of the list, however it was read, never is one
            let mut now: Option<(u32, Value)> = None;
            let mut mine = vec![];
            let mut lost = 0;
            for (r, v) in &list {
                if !marked(v) {
                    let next = width.get(&(r + 1)).copied().unwrap_or(0);
                    let own = width.get(r).copied().unwrap_or(0);
                    let text = as_text(v).is_some();
                    let label = own <= 1 || text && own <= 2 && own * 3 < next;
                    let fit = !label && !is_head(v) && !sums(*r);
                    now = fit.then(|| (*r, (*v).clone()));
                    continue;
                }
                match &mut now {
                    Some((q, v)) if *q + 1 == *r => {
                        *q = *r;
                        mine.push((*r, col.c, v.clone()));
                    }
                    _ => {
                        now = None;
                        lost += 1;
                    }
                }
            }
            if mine.len() > lost * 4 {
                out.extend(mine);
            }
        }
    }
    out
}

/// Puts the values in place of the marks and keeps the marks in `Sheet::marks`.
pub(crate) fn resolve(book: &mut Book) {
    let words: BTreeSet<String> = book.sheets.iter().flat_map(local).collect();
    let look = |sure: &BTreeSet<String>| -> Vec<_> {
        let sheets = book.sheets.iter();
        sheets.map(|s| found(book, s, &words, sure)).collect()
    };
    let mut all = look(&BTreeSet::new());
    let mut sure = BTreeSet::new();
    for (s, of) in book.sheets.iter().zip(&all) {
        let mark = |x: &(u32, u32, Value)| Some(plain(as_text(&s.get(x.0, x.1)?.value)?));
        sure.extend(of.iter().filter_map(mark));
    }
    if sure.iter().any(|w| ANSWERS.contains(&w.as_str())) {
        all = look(&sure);
    }
    for (s, found) in book.sheets.iter_mut().zip(all) {
        for (r, c, v) in found {
            let Some(row) = s.index.get(&r).map(|i| &mut s.rows[*i]) else {
                continue;
            };
            let Ok(k) = row.cells.binary_search_by_key(&c, |x| x.c) else {
                continue;
            };
            let old = std::mem::replace(&mut row.cells[k].value, v);
            if let Value::Text(t) = old {
                s.marks.insert((r, c), t.to_string());
            }
        }
    }
}
/// What a person should know: which mark was read as the value above, and where.
pub(crate) fn note(marks: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    marks
        .iter()
        .map(|(mark, sheets)| {
            let more = match sheets.len().saturating_sub(4) {
                0 => String::new(),
                n => format!(" and {n} more"),
            };
            let some = sheets[..sheets.len().min(4)].join(", ");
            format!(
                "The mark {} was read as the value above it on: {some}{more}.",
                mark.trim()
            )
        })
        .collect()
}
