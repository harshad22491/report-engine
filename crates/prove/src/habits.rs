//! What a workbook leaves empty though it means something: a value written once, on the first line of a
//! day or of a merged block, and a column nobody filled for a whole month.
use find::cell::{key, Key, BLANK};
use find::reg::Reg;
use model::Value;
use std::collections::{BTreeMap, HashSet};

/// One line of the workbook and what the SELECT gives for it.
pub struct At<'a> {
    pub line: usize,
    pub made: &'a Value,
}
#[derive(Debug, Default)]
pub struct Habit {
    /// Lines whose empty cell means the value above, the line that has it, and the value.
    pub above: Vec<(usize, usize, Value)>,
    /// Sheets that do so.
    pub once: Vec<String>,
    /// Sheets on which the column is empty from top to bottom, though later ones have it.
    pub empty: Vec<String>,
}

/// `at` in the order of the workbook; `same`: does the workbook's value agree with one of the SELECT?
pub fn habit(reg: &Reg, f: usize, at: &[At], same: &dyn Fn(&Value, &Value) -> bool) -> Habit {
    let mut out = Habit::default();
    let mut sheets: BTreeMap<&str, Vec<&At>> = BTreeMap::new();
    for a in at {
        sheets.entry(reg.sheet(a.line)).or_default().push(a);
    }
    let y = |l: usize| &reg.f[f].y[l];
    let last = |v: &Vec<&At>| v.iter().filter_map(|a| reg.d[a.line]).max();
    let filled = |v: &Vec<&At>| v.iter().filter(|a| !y(a.line).is_blank()).count();
    for (name, v) in &sheets {
        if filled(v) == 0 {
            // people stopped for a while; a column that is empty to the end is another matter
            let on = sheets
                .values()
                .any(|o| last(o) > last(v) && o.len() >= 10 && filled(o) * 2 > o.len());
            let given = v.iter().filter(|a| !a.made.is_blank()).count();
            if on && given >= 10 && !name.is_empty() {
                out.empty.push(name.to_string());
            }
            continue;
        }
        let mut above: Option<(usize, &Value)> = None;
        let mut before: Option<Key> = None;
        let (mut n, mut right, mut heads, mut again) = (0, 0, 0, 0);
        let mut fill = vec![];
        for a in v {
            let k = key(a.made);
            if !y(a.line).is_blank() {
                above = Some((a.line, y(a.line)));
                heads += 1;
                again += (before == Some(k)) as usize;
            } else if let (Some((head, up)), true) = (above, k != BLANK) {
                n += 1;
                right += same(up, a.made) as usize;
                fill.push((a.line, head, up.clone()));
            }
            before = Some(k);
        }
        // written again under the same value: then an empty cell is an empty cell
        if n >= 3 && right * 10 >= n * 9 && again * 5 <= heads {
            out.above.extend(fill);
            out.once.push(name.to_string());
        }
    }
    out
}
/// The lines that belong to one of these sheets.
pub fn on(reg: &Reg, sheets: &[String], lines: impl Iterator<Item = usize>) -> HashSet<usize> {
    lines
        .filter(|l| sheets.iter().any(|s| s == reg.sheet(*l)))
        .collect()
}
