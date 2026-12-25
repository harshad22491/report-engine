//! Ditto marks: `"`, `do`, `-do-`, `idem` stand for the value above them.
use find::cell::{key, Key};
use model::{Region, Value};
use std::collections::HashMap;

/// A mark, and whether it could be a value of its own as well (a bare `do`).
fn mark(v: &Value) -> Option<bool> {
    let Value::Text(t) = v else { return None };
    let t = t.trim();
    if t.is_empty() || t.chars().count() > 14 {
        return None;
    }
    let sign = |c: char| {
        matches!(
            c,
            '"' | '\u{201c}'
                | '\u{201d}'
                | '\u{201e}'
                | '\u{3003}'
                | '\u{2033}'
                | '\''
                | '\u{2019}'
                | '\u{2032}'
                | ','
        )
    };
    let strong = |c: char| !matches!(c, '\'' | '\u{2019}' | '\u{2032}' | ',');
    let filler = |c: char| matches!(c, '-' | '.' | '_' | ' ' | '=' | '\u{2013}' | '\u{2014}');
    let core: Vec<char> = t.chars().filter(|c| !filler(*c)).collect();
    if !core.is_empty() && core.iter().all(|c| sign(*c)) {
        return (core.iter().any(|c| strong(*c)) || core.len() == 2).then_some(false);
    }
    let word: String = t.trim_matches(filler).to_lowercase();
    match word.as_str() {
        "ditto" | "dito" | "idem" | "as above" | "same as above" => Some(false),
        // `DO` may be a code, `do.` and `-do-` are none
        "do" | "id" => Some(word.len() == t.len()),
        _ => None,
    }
}
/// Does a bare word count as a mark in this column? Only beside sure marks, or among longer values.
fn bare_counts<'a>(cells: impl Iterator<Item = &'a Value>) -> bool {
    let (mut short, mut all, mut sure) = (0, 0, false);
    for v in cells {
        match mark(v) {
            Some(bare) => sure |= !bare,
            None if v.is_blank() => {}
            None => {
                all += 1;
                short += matches!(v, Value::Text(t) if t.trim().chars().count() <= 3) as usize;
            }
        }
    }
    sure || short * 2 < all
}
fn is(v: &Value, bare: bool) -> bool {
    mark(v).is_some_and(|b| !b || bare)
}
fn place(at: &str) -> Option<(&str, &str)> {
    let (sheet, cell) = at.rsplit_once('!')?;
    let letters = cell.trim_end_matches(|c: char| c.is_ascii_digit());
    Some((sheet, letters))
}
/// Puts the value above in place of every mark of a list. The cells keep their places.
pub fn fill(r: &mut Region) {
    for f in 0..r.fields.len() {
        let bare = bare_counts(r.rows.iter().filter_map(|x| Some(&x.cells.get(f)?.value)));
        let mut last: HashMap<(String, String), Value> = HashMap::new();
        let mut kinds: HashMap<Key, (usize, String)> = HashMap::new();
        for row in &mut r.rows {
            let Some(c) = row.cells.get_mut(f) else {
                continue;
            };
            let Some((sheet, col)) = place(&c.at) else {
                continue;
            };
            let at = (sheet.to_string(), col.to_string());
            if !is(&c.value, bare) {
                if !c.value.is_blank() {
                    last.insert(at, c.value.clone());
                }
                continue;
            }
            let Some(v) = last.get(&at) else { continue };
            let how = find::cell::show(&c.value).trim().to_string();
            kinds.entry(key(&c.value)).or_insert((0, how)).0 += 1;
            c.value = v.clone();
        }
        let n: usize = kinds.values().map(|k| k.0).sum();
        if n > 0 {
            let mut v: Vec<(usize, String)> = kinds.into_values().collect();
            v.sort_by(|a, b| b.cmp(a));
            let signs: Vec<&str> = v.iter().take(4).map(|x| x.1.as_str()).collect();
            r.fields[f].notes.push(format!(
                "{n} cells hold a ditto mark ({}); they are read as the value above",
                signs.join(" ")
            ));
        }
    }
}
/// The same for the rows of a SELECT, down each column; the columns where there were any.
pub fn fill_rows(rows: &mut [Vec<Value>]) -> Vec<usize> {
    let mut out = vec![];
    for c in 0..rows.first().map_or(0, |r| r.len()) {
        let bare = bare_counts(rows.iter().map(|r| &r[c]));
        if !rows.iter().any(|r| is(&r[c], bare)) {
            continue;
        }
        let mut last: Option<Value> = None;
        for r in rows.iter_mut() {
            if is(&r[c], bare) {
                if let Some(v) = &last {
                    r[c] = v.clone();
                    out.push(c);
                }
            } else if !r[c].is_blank() {
                last = Some(r[c].clone());
            }
        }
    }
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Cell, Field, Record};
    fn list(v: &[&str]) -> Region {
        Region {
            fields: vec![Field::default()],
            rows: (v.iter().enumerate())
                .map(|(i, v)| Record {
                    cells: vec![Cell {
                        value: Value::text(v),
                        at: format!("{}!B{}", if i < 6 { "a" } else { "b" }, i + 3),
                        formula: false,
                    }],
                })
                .collect(),
            ..Default::default()
        }
    }
    fn read(v: &[&str]) -> Vec<String> {
        let mut r = list(v);
        fill(&mut r);
        r.rows
            .iter()
            .map(|x| find::cell::show(&x.cells[0].value))
            .collect()
    }
    #[test]
    fn marks_stand_for_the_value_above() {
        let v = [
            "Stone", "\"", "-do-", "Sand", "do", "\u{3003}", "''", "Lime", "Idem.",
        ];
        // nothing stands above the first line of a sheet
        let w = [
            "Stone", "Stone", "Stone", "Sand", "Sand", "Sand", "''", "Lime", "Lime",
        ];
        assert_eq!(read(&v), w);
    }
    #[test]
    fn values_that_look_like_marks() {
        let v = ["UP", "DO", "MH", "DO", "GJ", "ID", "KA", "DO"];
        assert_eq!(read(&v), v);
        let v = ["5'", "-", "do it", "a \"b\"", "6\"", "id 4"];
        assert_eq!(read(&v), v);
    }
}
