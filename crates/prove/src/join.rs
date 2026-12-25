//! One report that the reader found as several lists: the same headings over other months, on other sheets
//! or in other files. One definition covers them all.
use crate::bare;
use crate::narrow::{dialect, narrow};
use crate::span::span_of;
use find::cell::{clean, key, text_date, Key, BLANK};
use find::reg::Reg;
use model::*;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// The headings without case and signs; the second of two equal ones says so.
fn named(r: &Region) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    // a title over the whole list is no part of its headings
    let own: Vec<&Field> = r.fields.iter().filter(|f| !f.derived).collect();
    let title = own
        .first()
        .and_then(|f| Some(f.heading.split_once(" / ")?.0));
    let title = title.filter(|t| {
        let under = |f: &&Field| f.heading.split_once(" / ").is_some_and(|x| x.0 == *t);
        own.len() >= 4 && own.iter().all(under)
    });
    for f in &r.fields {
        let h = match title.filter(|_| !f.derived) {
            Some(t) => bare(&f.heading[t.len() + 3..]),
            None => bare(&f.heading),
        };
        let n = out
            .iter()
            .filter(|o| o.split('#').next() == Some(&h))
            .count();
        out.push(if n > 0 { format!("{h}#{n}") } else { h });
    }
    out
}
fn own(r: &Region) -> HashSet<String> {
    let f = named(r).into_iter().zip(&r.fields);
    f.filter(|f| !f.1.derived).map(|f| f.0).collect()
}
/// The same headings, but for one in ten; and dates that hardly overlap: two branches on two sheets are
/// two reports.
fn one_report(a: &Region, b: &Region) -> bool {
    let (p, q) = (own(a), own(b));
    let both = p.intersection(&q).count();
    if both < 2 || both * 10 < p.len().max(q.len()) * 9 {
        return false;
    }
    let cross = |r: &Region| matches!(r.layout, Layout::Cross { .. });
    if cross(a) != cross(b) {
        return false;
    }
    let days = |r: &Region| {
        let g = Reg::new(r);
        let h = g.day.map(|d| bare(&g.f[d].heading));
        let s = span_of(&g)?;
        let d: HashSet<_> = (0..g.n())
            .filter(|l| !s.odd[*l])
            .filter_map(|l| g.d[l])
            .collect();
        Some((h, d))
    };
    let (Some((h, d)), Some((i, e))) = (days(a), days(b)) else {
        return false;
    };
    h == i && d.intersection(&e).count() * 10 <= d.len().min(e.len())
}
/// A piece of a bigger list that the reader took for a list of its own: the index of that list, and why.
/// Its headings are values of the list, or some of the list's headings over a few of its lines.
pub fn piece_of(regions: &[Region], i: usize) -> Option<(usize, &'static str)> {
    let me = &regions[i];
    let family = |r: &Region| r.id.rsplit_once(" / ").map(|x| x.0.to_string());
    let sheets = |r: &Region| -> HashSet<String> {
        let c = r.rows.iter().flat_map(|x| &x.cells);
        c.filter_map(|c| Some(c.at.rsplit_once('!')?.0.to_string()))
            .collect()
    };
    let last = |h: &str| bare(h.rsplit(" / ").next().unwrap_or(h));
    let heads = |r: &Region| -> Vec<String> {
        let own = r.fields.iter().filter(|f| !f.derived);
        own.map(|f| f.heading.clone()).collect()
    };
    let (mine, n, on) = (heads(me), me.rows.len(), sheets(me));
    let known = |r: &Region| -> HashSet<Key> {
        let c = r.rows.iter().flat_map(|x| &x.cells);
        c.map(|c| key(&clean(&c.value)))
            .filter(|k| *k != BLANK)
            .collect()
    };
    let big = |j: &usize| {
        let r = &regions[*j];
        *j != i
            && r.workbook == me.workbook
            && (family(r) == family(me) || on.is_subset(&sheets(r)))
    };
    let j = (0..regions.len())
        .filter(big)
        .max_by_key(|j| regions[*j].rows.len())?;
    let whole = &regions[j];
    if n * 2 <= whole.rows.len() {
        let (a, b) = (known(me), known(whole));
        let data = |h: &String| {
            let first = h.split(" / ").next().unwrap_or(h);
            let v = clean(&Value::text(first));
            let word = first.chars().any(|c| c.is_alphabetic());
            text_date(first, false).is_some()
                || v.as_date().is_some()
                || word && (a.contains(&key(&v)) || b.contains(&key(&v)))
        };
        let real: Vec<&String> = mine.iter().filter(|h| !h.starts_with("Column ")).collect();
        if !real.is_empty() && real.iter().filter(|h| data(h)).count() * 2 >= real.len() {
            return Some((j, "its headings are values, not headings"));
        }
    }
    let theirs: HashSet<String> = heads(whole).iter().map(|h| last(h)).collect();
    let few: HashSet<String> = mine.iter().map(|h| last(h)).collect();
    let part = few.len() >= 2 && few.is_subset(&theirs) && few.len() * 10 <= theirs.len() * 7;
    (part && n * 6 <= whole.rows.len()).then_some((j, "it has a few of the same headings"))
}
/// The heading that says from which sheet a line is, where a list stands once per sheet.
pub const SHEET: &str = "Sheet";
/// Lists that are one report, by their indexes.
#[derive(Clone, Debug, Default)]
pub struct Group {
    pub of: Vec<usize>,
    /// The same dates on every sheet: a list per branch or per shift.
    pub sheets: bool,
}
fn sheets_of(r: &Region) -> BTreeSet<String> {
    let c = r.rows.iter().flat_map(|x| &x.cells);
    c.filter_map(|c| Some(c.at.rsplit_once('!')?.0.to_string()))
        .collect()
}
/// The same list for another branch: one sheet each, the same headings but for a few that stand in the
/// same column under another name, and the same dates.
fn sister(a: &Region, b: &Region) -> bool {
    let (s, t) = (sheets_of(a), sheets_of(b));
    if a.workbook != b.workbook || s.len() != 1 || t.len() != 1 || s == t {
        return false;
    }
    if a.layout != Layout::List || b.layout != Layout::List {
        return false;
    }
    let days = |r: &Region| {
        let g = Reg::new(r);
        let s = span_of(&g)?;
        Some((bare(&g.f[g.day?].heading), s.from, s.to))
    };
    let (Some(x), Some(y)) = (days(a), days(b)) else {
        return false;
    };
    let (p, q) = (own(a), own(b));
    let both = p.intersection(&q).count();
    let most = p.len().max(q.len());
    let (all, at) = places(&[a, b], true);
    let new = all.len() - a.fields.len();
    let left = a.fields.len() - at[1].iter().filter(|i| **i < a.fields.len()).count();
    x.0 == y.0
        && both >= 3
        && both * 10 >= most * 6
        && (new + left) * 10 <= most
        && x.1.max(y.1) <= x.2.min(y.2)
}
/// Which regions belong together, the earliest dates first.
pub fn groups(regions: &[Region]) -> Vec<Group> {
    let mut out: Vec<Vec<usize>> = vec![];
    for i in 0..regions.len() {
        match out
            .iter_mut()
            .find(|g| g.iter().all(|j| one_report(&regions[*j], &regions[i])))
        {
            Some(g) => g.push(i),
            None => out.push(vec![i]),
        }
    }
    for g in &mut out {
        g.sort_by_key(|i| (span_of(&Reg::new(&regions[*i])).map(|s| s.from), *i));
    }
    // one list per sheet, from three on: two may be two shifts with rules of their own
    let mut all: Vec<Group> = vec![];
    let mut had = vec![false; out.len()];
    for i in 0..out.len() {
        if had[i] {
            continue;
        }
        let first = |g: &Vec<usize>| &regions[g[0]];
        let one = |g: &Vec<usize>| {
            let s: BTreeSet<String> = g.iter().flat_map(|k| sheets_of(&regions[*k])).collect();
            (s.len() == 1).then(|| s.into_iter().next()).flatten()
        };
        let mut same = vec![i];
        let mut names: Vec<Option<String>> = vec![one(&out[i])];
        for j in i + 1..out.len() {
            if had[j] || names[0].is_none() || !sister(first(&out[i]), first(&out[j])) {
                continue;
            }
            // two lists on one sheet are its older and its newer part, or no sisters at all
            let n = one(&out[j]);
            if n.is_some() && !names.contains(&n) {
                names.push(n);
                same.push(j);
            }
        }
        let sheets = same.len() >= 3;
        if !sheets {
            same.truncate(1);
        }
        same.iter().for_each(|j| had[*j] = true);
        all.push(Group {
            of: same.iter().flat_map(|j| out[*j].clone()).collect(),
            sheets,
        });
    }
    all
}
fn far(first: &Region, r: &Region) -> String {
    match first.workbook == r.workbook {
        true => String::new(),
        false => format!("[{}]", r.workbook),
    }
}
/// The headings of the whole, and for each list where its own stand among them. `sheets`: a heading that is
/// left stands for the one in the same column of the first list, whatever it is called.
fn places(parts: &[&Region], sheets: bool) -> (Vec<Field>, Vec<Vec<usize>>) {
    let mut all = parts[0].fields.clone();
    let mut names = named(parts[0]);
    let mut out: Vec<Vec<usize>> = vec![(0..all.len()).collect()];
    for r in &parts[1..] {
        let theirs = named(r);
        let mut at: Vec<Option<usize>> = theirs
            .iter()
            .map(|h| names.iter().position(|n| n == h))
            .collect();
        for (i, f) in r.fields.iter().enumerate() {
            if at[i].is_some() {
                continue;
            }
            let same = (0..parts[0].fields.len()).find(|k| {
                let o = &all[*k];
                !o.derived && !f.derived && !f.letter.is_empty() && o.letter == f.letter
            });
            let k = same.filter(|k| sheets && !at.contains(&Some(*k)));
            at[i] = Some(match k {
                Some(k) => {
                    if all[k].heading != f.heading && !all[k].also.contains(&f.heading) {
                        all[k].also.push(f.heading.clone());
                    }
                    k
                }
                None => {
                    names.push(theirs[i].clone());
                    all.push(f.clone());
                    all.len() - 1
                }
            });
        }
        out.push(at.into_iter().flatten().collect());
    }
    (all, out)
}
/// All lines under the headings of the first list. Cells of other files say so in their place.
/// `sheets`: a list per sheet, whose name becomes a heading.
pub fn together(parts: &[&Region], sheets: bool) -> Region {
    let (fields, at) = places(parts, sheets);
    let mut out = parts[0].clone();
    out.rows.clear();
    for (r, at) in parts.iter().zip(&at) {
        let file = far(parts[0], r);
        for row in &r.rows {
            let mut cells = vec![Cell::default(); fields.len()];
            for (c, to) in row.cells.iter().zip(at) {
                cells[*to] = c.clone();
                if !c.at.is_empty() {
                    cells[*to].at = format!("{file}{}", c.at);
                }
            }
            if sheets {
                let on = row.cells.iter().find_map(|c| c.at.rsplit_once('!'));
                cells.push(Cell {
                    value: on.map_or(Value::Null, |x| Value::text(x.0)),
                    ..Default::default()
                });
            }
            out.rows.push(Record { cells });
        }
    }
    out.fields = fields;
    if sheets {
        out.fields.push(Field {
            heading: SHEET.into(),
            derived: true,
            ..Default::default()
        });
    }
    out
}
/// The finding of the whole, for each list by itself: its own headings, its own mistakes. `sheets`: how
/// the SELECT names each sheet, where the lists stand on a sheet each; its rows are narrowed to them.
pub fn apart(
    f: &Finding,
    parts: &[&Region],
    sheets: Option<&BTreeMap<String, String>>,
) -> Vec<Finding> {
    let sheet = |at: &str| {
        at.rsplit_once('!')
            .map_or(at.to_string(), |x| x.0.to_string())
    };
    let (whole, places) = places(parts, sheets.is_some());
    parts
        .iter()
        .enumerate()
        .map(|(k, r)| {
            // the whole's heading for each of a list's own
            let theirs: Vec<(Option<usize>, &Field)> =
                places[k].iter().map(|i| Some(*i)).zip(&r.fields).collect();
            let file = far(parts[0], r);
            let cells: HashSet<String> = r
                .rows
                .iter()
                .flat_map(|r| &r.cells)
                .filter(|c| !c.at.is_empty())
                .map(|c| format!("{file}{}", c.at))
                .collect();
            let on: HashSet<String> = cells.iter().map(|c| sheet(c)).collect();
            let mut o = f.clone();
            o.region = r.id.clone();
            o.fields = theirs
                .iter()
                .map(|(i, own)| {
                    let mut x =
                        i.and_then(|i| f.fields.get(i))
                            .cloned()
                            .unwrap_or_else(|| FieldFinding {
                                heading: String::new(),
                                source: Source::Unsure {
                                    best: None,
                                    why: "Not proven.".into(),
                                },
                                confidence: 0.0,
                                score: Score::default(),
                                explain: "Not proven.".into(),
                            });
                    if let Source::Rule(Expr::Col { alias, column })
                    | Source::RuleThenTyped(Expr::Col { alias, column }) = &mut x.source
                    {
                        if alias == WrittenSql::ALIAS {
                            *column = own.heading.clone();
                        }
                    }
                    x.heading = own.heading.clone();
                    x
                })
                .collect();
            if let Some(names) = sheets {
                o.sql = o.sql.and_then(|mut q| {
                    q.text = narrow(
                        &q.text,
                        dialect(&q.dialect)?,
                        &q.columns.iter().find(|c| c.0 == SHEET)?.1,
                        names.get(on.iter().next()?)?,
                    )?;
                    q.key.retain(|h| h != SHEET);
                    q.columns.retain(|c| c.0 != SHEET);
                    Some(q)
                });
            }
            if let Some(q) = &mut o.sql {
                for h in q
                    .key
                    .iter_mut()
                    .chain(q.columns.iter_mut().map(|c| &mut c.0))
                {
                    let own = theirs
                        .iter()
                        .find(|t| t.0.is_some_and(|i| whole[i].heading == *h));
                    if let Some((_, own)) = own {
                        *h = own.heading.clone();
                    }
                }
            }
            o.mistakes.retain_mut(|m| {
                // a cell, or the sheet a forgotten row belongs on
                let here = match m.at.contains('!') {
                    true => cells.contains(&m.at),
                    false => on.contains(&m.at) || k == 0 && m.at.is_empty(),
                };
                if here && !file.is_empty() {
                    m.at = m.at.replacen(&file, "", 1);
                }
                here
            });
            o
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    /// `n` lines on `sheet` from row `row` on; each heading with the values of its column.
    fn list(id: &str, sheet: &str, row: usize, n: usize, cols: &[(&str, &[&str])]) -> Region {
        let cell = |c: usize, l: usize| Cell {
            value: match cols[c].1 {
                [] => Value::Int((l * 7 + c) as i64),
                v => Value::text(v[l % v.len()]),
            },
            at: format!("{sheet}!{}{}", char::from(b'A' + c as u8), row + l),
            formula: false,
        };
        Region {
            id: format!("B.xlsx / {id}"),
            workbook: "B.xlsx".into(),
            fields: cols
                .iter()
                .map(|c| Field {
                    heading: c.0.into(),
                    ..Default::default()
                })
                .collect(),
            rows: (0..n)
                .map(|l| Record {
                    cells: (0..cols.len()).map(|c| cell(c, l)).collect(),
                })
                .collect(),
            ..Default::default()
        }
    }
    #[test]
    fn pieces_of_a_list() {
        let main: &[(&str, &[&str])] = &[
            ("NO", &[]),
            ("NAME", &["one", "two", "three"]),
            ("MODE", &["CASH", "BANK"]),
            ("QTY", &[]),
        ];
        let r = [
            list("month sheets / 1", "May", 5, 300, main),
            // a line of the list was taken for the headings
            list(
                "month sheets / 2",
                "May",
                40,
                60,
                &[("BANK", &["CASH", "BANK"]), ("two", &["one", "two"])],
            ),
            // a day over a few of the headings
            list(
                "month sheets / 3",
                "May",
                5,
                20,
                &[("02/05/2026 / QTY", &[]), ("02/05/2026 / MODE", &["CASH"])],
            ),
            list(
                "month sheets / 4",
                "Jun",
                5,
                20,
                &[("QTY", &[]), ("MODE", &["CASH"])],
            ),
            // lists of their own: the same headings for another month, another sheet, a list beside it
            list("month sheets / 5", "Feb", 5, 28, main),
            list(
                "Rates / 1",
                "Rates",
                1,
                9,
                &[("Column A", &["one", "two"]), ("Column B", &[])],
            ),
            list(
                "month sheets / 6",
                "May",
                5,
                9,
                &[("Cheque", &[]), ("Party", &["one"])],
            ),
        ];
        let got: Vec<Option<usize>> = (0..r.len()).map(|i| piece_of(&r, i).map(|p| p.0)).collect();
        assert_eq!(got, [None, Some(0), Some(0), Some(0), None, None, None]);
    }
    #[test]
    fn a_title_is_no_heading() {
        let h = |t: &str| -> Region {
            let own: Vec<String> = ["A", "B", "C", "D"]
                .iter()
                .map(|h| format!("{t}{h}"))
                .collect();
            let c: Vec<(&str, &[&str])> = own.iter().map(|h| (h.as_str(), &[][..])).collect();
            list("month sheets / 1", "May", 5, 3, &c)
        };
        assert_eq!(named(&h("SHOP / ")), named(&h("")));
    }
}
