//! One report that the reader found as several lists: the same headings over other months, on other sheets
//! or in other files. One definition covers them all.
use crate::bare;
use crate::span::span;
use find::reg::Reg;
use model::*;
use std::collections::HashSet;

/// The headings without case and signs; the second of two equal ones says so.
fn named(r: &Region) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for f in &r.fields {
        let h = bare(&f.heading);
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
        let s = span(&g.d)?;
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
        g.sort_by_key(|i| (span(&Reg::new(&regions[*i]).d).map(|s| s.from), *i));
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
