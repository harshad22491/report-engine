//! Which of the differences are told to people. A list in which most entries are no mistakes is not read twice:
//! what has one cause is asked once, and what is told cell by cell must look like the slip of a hand.
use crate::cell::*;
use crate::reg::Reg;
use model::*;
use std::collections::BTreeMap;
use MistakeKind::*;

/// It can be seen how the value came about.
fn slip(m: &Mistake) -> bool {
    matches!(m.kind, DigitsSwapped | DecimalPoint | Typo | WrongRow)
        || m.kind == WrongDay && m.confidence >= 0.8
}
fn row_kind(m: &Mistake) -> bool {
    matches!(m.kind, MissingRow | ExtraRow | DoubleRow)
}
/// Something to ask once, in place of many cells.
pub fn question(m: &Mistake) -> bool {
    m.kind == Other && m.in_book.is_blank() && m.expected.is_blank()
}
fn ask(of: &[Mistake], explain: String) -> Mistake {
    Mistake {
        at: of[0].at.clone(),
        heading: of[0].heading.clone(),
        in_book: Value::Null,
        expected: Value::Null,
        kind: Other,
        explain,
        confidence: 0.4,
    }
}
fn cells(of: &[Mistake]) -> String {
    let mut s: Vec<&str> = of.iter().take(3).map(|m| m.at.as_str()).collect();
    if of.len() > 3 {
        s.push("...");
    }
    s.join(", ")
}
/// Sheet and line of a cell.
fn line(at: &str) -> &str {
    let (sheet, cell) = at.rsplit_once('!').unwrap_or(("", at));
    let digits = cell.trim_start_matches(|c: char| !c.is_ascii_digit());
    // the sheet and the line number, without the column between them
    if digits.is_empty() {
        at
    } else {
        &at[if sheet.is_empty() { 0 } else { sheet.len() + 1 } + cell.len() - digits.len()..]
    }
}

pub fn sift(reg: &Reg, columns: usize, all: &mut Vec<Mistake>) {
    let n = reg.n();
    let few = |least: usize, share: f64| (least as f64).max(n as f64 * share) as usize;
    let mut out: Vec<Mistake> = vec![];
    let mut asked: Vec<Mistake> = vec![];
    let (rows, cell): (Vec<Mistake>, Vec<Mistake>) = all.drain(..).partition(row_kind);

    // a column at a time: the same difference again and again, or more differences than hands make
    let mut by: BTreeMap<String, Vec<Mistake>> = BTreeMap::new();
    for m in cell {
        by.entry(m.heading.clone()).or_default().push(m);
    }
    for (_, v) in by {
        let mut pair: BTreeMap<(Key, Key), usize> = BTreeMap::new();
        let k = |m: &Mistake| (key(&m.in_book), key(&m.expected));
        v.iter().for_each(|m| *pair.entry(k(m)).or_default() += 1);
        let (same, rest): (Vec<Mistake>, Vec<Mistake>) = v
            .into_iter()
            .partition(|m| pair[&k(m)] >= 3 && !m.in_book.is_blank() && !m.expected.is_blank());
        let mut groups: BTreeMap<(Key, Key), Vec<Mistake>> = BTreeMap::new();
        for m in same {
            groups.entry(k(&m)).or_default().push(m);
        }
        for g in groups.values() {
            let (y, x) = (show(&g[0].in_book), show(&g[0].expected));
            asked.push(ask(
                g,
                format!(
                    "{} lines say {y} where the database says {x} ({}). Is {y} right, or another word for it?",
                    g.len(),
                    cells(g)
                ),
            ));
        }
        let (clear, vague): (Vec<Mistake>, Vec<Mistake>) = rest.into_iter().partition(slip);
        for (part, most, why) in [
            (clear, few(8, 0.05), "Does another rule hold for them?"),
            (
                vague,
                few(2, 0.008),
                "Were they changed on purpose, or does another rule hold for them?",
            ),
        ] {
            if part.len() > most {
                asked.push(ask(
                    &part,
                    format!(
                        "{} lines differ from what the database gives ({}). {why}",
                        part.len(),
                        cells(&part)
                    ),
                ));
            } else {
                out.extend(part);
            }
        }
    }
    // most cells of one line: the line is wrong, not each cell
    let mut lines: BTreeMap<(String, String), Vec<Mistake>> = BTreeMap::new();
    for m in out.drain(..) {
        let sheet = m.at.rsplit_once('!').map_or("", |x| x.0).to_string();
        lines
            .entry((sheet, line(&m.at).to_string()))
            .or_default()
            .push(m);
    }
    for (_, mut v) in lines {
        v.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
        if v.len() >= 3 && v.len() * 2 >= columns {
            let words: Vec<&str> = v[1..].iter().map(|m| m.heading.as_str()).collect();
            let more = format!(" Also different in this line: {}.", words.join(", "));
            let mut first = v.remove(0);
            first.explain += &more;
            out.push(first);
        } else {
            out.extend(v);
        }
    }
    // rows of a kind
    for kind in [MissingRow, ExtraRow, DoubleRow] {
        let v: Vec<Mistake> = rows.iter().filter(|m| m.kind == kind).cloned().collect();
        if v.len() <= few(5, 0.02) {
            out.extend(v);
            continue;
        }
        let what = match kind {
            MissingRow => "rows of the database are not in the workbook",
            ExtraRow => "lines of the workbook are not in the database",
            _ => "lines are there twice",
        };
        let some: Vec<String> = v
            .iter()
            .take(3)
            .map(|m| show(&m.expected))
            .filter(|s| !s.is_empty())
            .collect();
        let some = if some.is_empty() {
            cells(&v)
        } else {
            some.join(", ")
        };
        asked.push(ask(
            &v,
            format!(
                "{} {what} ({some}, ...). Is there a reason to leave them out or in?",
                v.len()
            ),
        ));
    }
    out.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    asked.truncate(12);
    out.extend(asked);
    *all = out;
}
