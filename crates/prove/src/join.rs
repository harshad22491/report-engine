//! One report that the reader found as several lists: the same headings over other months, on other sheets
//! or in other files. One definition covers them all.
use crate::bare;
use crate::span::span_of;
use find::cell::{clean, key, text_date, Key, BLANK};
use find::reg::Reg;
use model::*;
use std::collections::HashSet;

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
/// Which regions belong together: lists of indexes, the earliest dates first.
pub fn groups(regions: &[Region]) -> Vec<Vec<usize>> {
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
    out
}
fn far(first: &Region, r: &Region) -> String {
    match first.workbook == r.workbook {
        true => String::new(),
        false => format!("[{}]", r.workbook),
    }
}
/// All lines under the headings of the first list. Cells of other files say so in their place.
pub fn together(parts: &[&Region]) -> Region {
    let mut out = parts[0].clone();
    let mut names = named(&out);
    for r in &parts[1..] {
        for (h, f) in named(r).into_iter().zip(&r.fields) {
            if !names.contains(&h) {
                names.push(h);
                out.fields.push(f.clone());
                out.rows
                    .iter_mut()
                    .for_each(|r| r.cells.push(Cell::default()));
            }
        }
    }
    for r in &parts[1..] {
        let theirs = named(r);
        let at: Vec<Option<usize>> = names
            .iter()
            .map(|h| theirs.iter().position(|t| t == h))
            .collect();
        let file = far(parts[0], r);
        out.rows.extend(r.rows.iter().map(|row| {
            Record {
                cells: at
                    .iter()
                    .map(|i| {
                        let mut c = i
                            .and_then(|i| row.cells.get(i))
                            .cloned()
                            .unwrap_or_default();
                        if !c.at.is_empty() {
                            c.at = format!("{file}{}", c.at);
                        }
                        c
                    })
                    .collect(),
            }
        }));
    }
    out
}
/// The finding of the whole, for each list by itself: its own headings, its own mistakes.
pub fn apart(f: &Finding, parts: &[&Region]) -> Vec<Finding> {
    let sheet = |at: &str| {
        at.rsplit_once('!')
            .map_or(at.to_string(), |x| x.0.to_string())
    };
    let whole = together(parts);
    let names = named(&whole);
    // the whole's heading for one of a list's own
    let of = |h: &String| names.iter().position(|n| n == h);
    parts
        .iter()
        .enumerate()
        .map(|(k, r)| {
            let theirs: Vec<(Option<usize>, &Field)> =
                named(r).iter().map(of).zip(&r.fields).collect();
            let file = far(parts[0], r);
            let cells: HashSet<String> = r
                .rows
                .iter()
                .flat_map(|r| &r.cells)
                .filter(|c| !c.at.is_empty())
                .map(|c| format!("{file}{}", c.at))
                .collect();
            let sheets: HashSet<String> = cells.iter().map(|c| sheet(c)).collect();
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
            if let Some(q) = &mut o.sql {
                for h in q
                    .key
                    .iter_mut()
                    .chain(q.columns.iter_mut().map(|c| &mut c.0))
                {
                    let own = theirs
                        .iter()
                        .find(|t| t.0.is_some_and(|i| whole.fields[i].heading == *h));
                    if let Some((_, own)) = own {
                        *h = own.heading.clone();
                    }
                }
            }
            o.mistakes.retain_mut(|m| {
                // a cell, or the sheet a forgotten row belongs on
                let here = match m.at.contains('!') {
                    true => cells.contains(&m.at),
                    false => sheets.contains(&m.at) || k == 0 && m.at.is_empty(),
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
