//! Where a proven rule and the workbook differ: whose fault, and what probably happened.
use crate::cell::*;
use crate::reg::*;
use model::*;

fn digits(s: &str) -> Vec<char> {
    s.chars().filter(|c| c.is_ascii_digit()).collect()
}
/// Two neighbours changed places, everything else the same.
fn swapped(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len() != b.len() {
        return false;
    }
    let d: Vec<usize> = (0..a.len()).filter(|i| a[*i] != b[*i]).collect();
    d.len() == 2 && d[1] == d[0] + 1 && a[d[0]] == b[d[1]] && a[d[1]] == b[d[0]]
}
/// Letters to change to turn one text into the other, given up after 3.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (
        a.to_uppercase().chars().collect(),
        b.to_uppercase().chars().collect(),
    );
    if a.len().abs_diff(b.len()) > 3 {
        return 9;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    let mut before = row.clone();
    for i in 1..=a.len() {
        let mut next = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let mut v = (row[j] + 1)
                .min(next[j - 1] + 1)
                .min(row[j - 1] + (a[i - 1] != b[j - 1]) as usize);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(before[j - 2] + 1);
            }
            next[j] = v;
        }
        before = std::mem::replace(&mut row, next);
    }
    row[b.len()]
}
fn plain(x: f64, dec: u8) -> String {
    let s = format!("{:.*}", dec as usize, x);
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

/// `above`: what the rule gives for the row above; `known`: does the value occur elsewhere in this column?
pub fn judge(
    f: &Fld,
    y: &Value,
    x: &Value,
    above: Option<&Value>,
    known: bool,
) -> (MistakeKind, String, f64) {
    use MistakeKind::*;
    let s = |v: &Value| match v {
        Value::Date(d) => d.format("%d/%m/%Y").to_string(),
        Value::DateTime(d) => d.format("%d/%m/%Y %H:%M").to_string(),
        v => show(v),
    };
    let (ys, xs) = (s(y), s(x));
    if y.is_blank() {
        return (Other, format!("Left empty; the database gives {xs}."), 0.5);
    }
    if x.is_blank() {
        return (
            Other,
            format!("The database has nothing here, the workbook says {ys}."),
            0.4,
        );
    }
    let from_above = above.is_some_and(|a| agree(y, a, f.dec) && !a.is_blank());
    let above_text = || {
        (
            WrongRow,
            format!("{ys} belongs to the row above; here it should be {xs}."),
            0.9,
        )
    };
    if let (Some(a), Some(b)) = (y.as_date(), x.as_date()) {
        let n = (a - b).num_days();
        if from_above && n.abs() > 1 {
            return above_text();
        }
        let how = match n.abs() {
            1 => "one day off".to_string(),
            k => format!("{k} days off"),
        };
        return (
            WrongDay,
            format!("{ys} is {how}; the database says {xs}."),
            if n.abs() <= 1 || n.abs() >= 28 {
                0.85
            } else {
                0.7
            },
        );
    }
    if let (Some(a), Some(b)) = (number(y), number(x)) {
        let (p, q) = (plain(a, f.dec.max(decimals(a)).min(4)), plain(b, f.dec));
        // rounded away behind the point, but only when enough figures are left to know it by
        let left = digits(&p).iter().skip_while(|c| **c == '0').count();
        let shift = |k: f64| {
            let gap = (a - b * k).abs();
            a != 0.0
                && b != 0.0
                && (gap < 1e-6 * a.abs() || left >= 3 && gap <= 0.51 / pow10(f.dec) * k.max(1.0))
        };
        if [10.0, 100.0, 1000.0, 0.1, 0.01, 0.001]
            .iter()
            .any(|k| shift(*k))
        {
            return (
                DecimalPoint,
                format!("The decimal point slipped: {ys} instead of {xs}."),
                0.95,
            );
        }
        if swapped(&p, &q)
            || swapped(
                &format!("{:.*}", f.dec as usize, a),
                &format!("{:.*}", f.dec as usize, b),
            )
        {
            return (
                DigitsSwapped,
                format!("Two digits changed places: {ys} instead of {xs}."),
                0.95,
            );
        }
        if from_above {
            return above_text();
        }
        let (dp, dq) = (digits(&p), digits(&q));
        if dp.len() == dq.len()
            && dp.len() > 1
            && dp.iter().zip(&dq).filter(|(a, b)| a != b).count() == 1
            || dp.len() > 2 && distance(&p, &q) == 1
        {
            return (
                Typo,
                format!("One digit is wrong: {ys} instead of {xs}."),
                0.75,
            );
        }
        return (Stale, format!("The workbook says {ys}, the database now says {xs}. It may have been changed after the row was written."), 0.55);
    }
    if swapped(&ys.to_uppercase(), &xs.to_uppercase()) && digits(&ys) != digits(&xs) {
        return (
            DigitsSwapped,
            format!("Two digits changed places: {ys} instead of {xs}."),
            0.95,
        );
    }
    if from_above {
        return above_text();
    }
    let d = distance(&ys, &xs);
    if !known && d <= 3 && d * 3 <= xs.chars().count().max(3) {
        return (Typo, format!("Spelt wrong: {ys} instead of {xs}."), 0.9);
    }
    if known {
        return (
            WrongCode,
            format!("{ys} is another entry of this list; the database says {xs}."),
            0.75,
        );
    }
    if d <= 3 {
        return (Typo, format!("Spelt wrong: {ys} instead of {xs}."), 0.7);
    }
    (
        Other,
        format!("The workbook says {ys}, the database says {xs}."),
        0.5,
    )
}
