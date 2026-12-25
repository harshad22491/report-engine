//! What the misses of a rule look like: slips of the hand in the workbook, or a wrong rule. A slip is a
//! changed digit, a moved point, the value of the line above or below, a misspelt word; people's slips
//! differ from each other and lie scattered. Whatever could be either does not count as a slip.
use crate::bare;
use chrono::{Datelike, NaiveDate};
use find::cell::{agree, key, number, round, show, Key};
use find::mistakes;
use find::reg::{Fld, Is};
use model::*;
use std::collections::{HashMap, HashSet};

/// One line that was paired with a row: its place in the workbook, what both say.
#[derive(Clone, Copy)]
pub struct Seen<'a> {
    pub line: usize,
    pub book: &'a Value,
    pub made: &'a Value,
    pub ok: bool,
    pub kept: bool,
    /// Another date of the same row is what the workbook says: no slip, but the sign of another rule.
    pub other: bool,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Look {
    /// The misses on the kept dates look like slips, all but one in three, and nothing ties them together.
    pub slips: bool,
    /// Without any exception.
    pub all: bool,
    /// Misses on the kept dates that a slip of the hand explains, each by itself; 0 when something ties them.
    pub explained: usize,
    /// Many misses, most of them the same step or factor.
    pub step: bool,
    /// Four or more lines in a row on the kept dates.
    pub run: bool,
    /// Whole numbers a little off, up and down, here and there: people counted wrong.
    pub count: bool,
}

/// What a miss has in common with others if a rule made it; true for a power of ten.
fn steps(f: &Fld, y: &Value, x: &Value) -> Vec<(String, bool)> {
    if let (Some(a), Some(b)) = (y.as_date(), x.as_date()) {
        let mut v = vec![(format!("{} days", (a - b).num_days()), false)];
        if a.day() == b.day() {
            let m = |d: NaiveDate| d.year() * 12 + d.month() as i32;
            // people often write the month or the year before
            v.push((format!("{} months", m(a) - m(b)), true));
        }
        return v;
    }
    if let (Some(a), Some(b)) = (number(y), number(x)) {
        let mut v = vec![(format!("+{}", round(a - b, f.dec.max(2))), false)];
        if a != 0.0 && b != 0.0 {
            let q = round(a / b, 3);
            let ten = [10.0, 100.0, 1000.0, 0.1, 0.01, 0.001].contains(&q);
            v.push((format!("x{q}"), ten));
        }
        return v;
    }
    // the same two words again
    vec![(format!("{}|{}", key(y), key(x)), false)]
}
/// The commonest step: how many misses have it, and whether it is a power of ten.
fn commonest(f: &Fld, misses: &[&Seen]) -> (usize, bool) {
    let mut c: HashMap<(String, bool), usize> = HashMap::new();
    for m in misses {
        for s in steps(f, m.book, m.made) {
            *c.entry(s).or_default() += 1;
        }
    }
    c.into_iter()
        .map(|((_, ten), n)| (n, ten))
        .max()
        .unwrap_or((0, false))
}
fn digits(x: f64, dec: u8) -> Vec<u8> {
    let s = format!("{:.*}", dec as usize, x.abs());
    s.bytes().filter(|b| b.is_ascii_digit()).collect()
}
/// One digit is another one, one too many or one too few; not a small change, which a rule that is a
/// little off gives as well, and not in round figures, which say too little.
fn one_digit(a: f64, b: f64, dec: u8) -> bool {
    let (p, q) = (digits(a, dec), digits(b, dec));
    let full = |d: &[u8]| {
        let end = d.iter().rposition(|c| *c != b'0').map_or(0, |i| i + 1);
        end >= 3
    };
    let little = (a - b).abs() < 0.02 * a.abs().max(b.abs());
    if !full(&p) || !full(&q) || (a < 0.0) != (b < 0.0) || little {
        return false;
    }
    if p.len() == q.len() {
        let d: Vec<usize> = (0..p.len()).filter(|i| p[*i] != q[*i]).collect();
        return d.len() == 1 && d[0] + 1 < p.len();
    }
    let (l, s) = if p.len() > q.len() {
        (&p, &q)
    } else {
        (&q, &p)
    };
    l.len() == s.len() + 1 && (0..l.len()).any(|i| l[..i] == s[..i] && l[i + 1..] == s[i..])
}
/// One key pressed twice: 233 for 23.
fn doubled(y: f64, x: f64, dec: u8) -> bool {
    let (l, s) = (digits(y, dec), digits(x, dec));
    s.len() >= 2
        && l.len() == s.len() + 1
        && (1..l.len()).any(|i| l[i] == l[i - 1] && l[..i] == s[..i] && l[i + 1..] == s[i..])
}
fn slip(f: &Fld, y: &Value, x: &Value, beside: &[&Value], known: bool, share: f64) -> bool {
    if y.is_blank() || x.is_blank() {
        return false;
    }
    // the workbook holds what belongs to the line above or below
    if share <= 0.1
        && beside
            .iter()
            .any(|b| agree(y, b, f.dec) && !agree(x, b, f.dec))
    {
        return true;
    }
    if let (Some(a), Some(b)) = (y.as_date(), x.as_date()) {
        if a.year() == b.year()
            && a.month() == b.month()
            && a.day() == b.day() % 10 * 10 + b.day() / 10
        {
            return a != b;
        }
        if (a - b).num_days().abs() <= 3 {
            return false;
        }
        let one = [
            a.year() != b.year(),
            a.month() != b.month(),
            a.day() != b.day(),
        ];
        let part = one.iter().filter(|c| **c).count() == 1
            && (!one[2] || a.day() % 10 == b.day() % 10 || a.day() / 10 == b.day() / 10);
        return part || a.year() == b.year() && a.day() == b.month() && a.month() == b.day();
    }
    let (kind, ..) = mistakes::judge(f, y, x, None, known);
    if let (Some(a), Some(b)) = (number(y), number(x)) {
        return matches!(kind, MistakeKind::DecimalPoint | MistakeKind::DigitsSwapped)
            || one_digit(a, b, f.dec)
            || doubled(a, b, f.dec);
    }
    let (p, q) = (bare(&show(y)), bare(&show(x)));
    !known
        && matches!(kind, MistakeKind::Typo | MistakeKind::DigitsSwapped)
        && p != q
        && !p.contains(&q)
        && !q.contains(&p)
}

fn lines_of(v: &[&Seen]) -> Vec<usize> {
    v.iter().map(|s| s.line).collect()
}
/// A count kept by hand that is seldom wrong, now a little less and now a little more, early and late.
fn miscounts(f: &Fld, seen: &[&Seen]) -> bool {
    let whole = |v: &Value| number(v).filter(|x| x.fract() == 0.0);
    let odd = |s: &&Seen| whole(s.made).is_none() && !s.made.is_blank();
    if f.is != Is::Number || f.dec > 0 || seen.iter().any(odd) {
        return false;
    }
    let misses: Vec<&&Seen> = seen.iter().filter(|s| !s.ok).collect();
    let off: Vec<(f64, f64)> = misses
        .iter()
        .filter_map(|s| Some((whole(s.book)?, whole(s.made)?)))
        .collect();
    let up = off.iter().filter(|x| x.0 > x.1).count();
    let mut size: Vec<f64> = off
        .iter()
        .map(|(a, b)| (a - b).abs() / b.abs().max(1.0))
        .collect();
    size.sort_by(f64::total_cmp);
    let mid = seen.len() / 2;
    let early = seen[..mid].iter().filter(|s| !s.ok).count();
    let late = misses.len() - early;
    misses.len() * 10 <= seen.len()
        && off.len() >= 4
        && off.len() * 10 >= misses.len() * 8
        && up.min(off.len() - up) >= 1 + off.len() / 8
        && size[size.len() / 2] <= 0.25
        && early.min(late) * 5 >= misses.len()
}

/// `seen` in any order; it is looked at in the order of the workbook. `tied`: do these lines share something the others do not?
pub fn look(f: &Fld, seen: &[Seen], tied: &dyn Fn(&[usize]) -> bool) -> Look {
    let mut seen: Vec<&Seen> = seen.iter().collect();
    seen.sort_by_key(|s| s.line);
    let misses: Vec<&Seen> = seen.iter().copied().filter(|s| !s.ok).collect();
    let kept: Vec<&Seen> = misses.iter().copied().filter(|s| s.kept).collect();
    let mut out = Look::default();
    // two words of a short list are often taken for each other; that alone is no pattern
    let (n, _) = commonest(f, &misses);
    out.step = f.is != Is::Text && n >= 8 && n * 10 >= misses.len() * 7;
    let (mut run, mut most) = (0, 0);
    for s in seen.iter().filter(|s| s.kept) {
        run = if s.ok { 0 } else { run + 1 };
        most = most.max(run);
    }
    out.run = most >= 4;
    out.count = !out.step && most < 3 && miscounts(f, &seen) && !tied(&lines_of(&misses));
    if kept.is_empty() || most >= 3 {
        return out;
    }
    // two in a row must be two different slips
    let pair = seen.windows(2).find(|w| w.iter().all(|s| s.kept && !s.ok));
    if pair.is_some_and(|w| commonest(f, w).0 > 1) {
        return out;
    }
    for of in [&misses, &kept] {
        let (n, ten) = commonest(f, of);
        if n >= 2 && n * 2 >= of.len() && (!ten || n >= 3 && n * 10 >= of.len() * 7) {
            return out;
        }
    }
    let mut count: HashMap<Key, usize> = HashMap::new();
    f.keys
        .iter()
        .for_each(|k| *count.entry(*k).or_default() += 1);
    let known: HashSet<Key> = seen.iter().filter(|s| s.ok).map(|s| key(s.book)).collect();
    let is_slip = |s: &&&Seen| {
        let i = seen.partition_point(|o| o.line < s.line);
        let beside: Vec<&Value> = [i.wrapping_sub(1), i + 1]
            .iter()
            .filter_map(|j| seen.get(*j))
            .filter(|o| o.line.abs_diff(s.line) == 1)
            .map(|o| o.made)
            .collect();
        if s.other {
            return false;
        }
        if day_off(s, seen.get(i.wrapping_sub(1)), seen.get(i + 1)) {
            return true;
        }
        let k = key(s.book);
        let share = count
            .get(&k)
            .map_or(0.0, |c| *c as f64 / f.filled.max(1) as f64);
        slip(f, s.book, s.made, &beside, known.contains(&k), share)
    };
    let slips = kept.iter().filter(is_slip).count();
    let lines: Vec<usize> = kept.iter().map(|s| s.line).collect();
    if tied(&lines) {
        return out;
    }
    out.explained = slips;
    out.slips = most < 2 && (kept.len() - slips) * 3 <= kept.len();
    out.all = slips == kept.len();
    out
}
/// The day before or after, where the lines around are right and the SELECT's date stands in their order.
fn day_off(s: &Seen, up: Option<&&Seen>, down: Option<&&Seen>) -> bool {
    let (Some(a), Some(b)) = (s.book.as_date(), s.made.as_date()) else {
        return false;
    };
    let near = |o: &&&Seen| o.line.abs_diff(s.line) == 1;
    let (up, down) = (up.filter(near), down.filter(near));
    let fits = |o: Option<&&Seen>, below: bool| {
        o.is_none_or(|o| {
            let d = o.made.as_date();
            o.ok && d.is_some_and(|d| if below { d >= b } else { d <= b })
        })
    };
    (a - b).num_days().abs() == 1
        && (up.is_some() || down.is_some())
        && fits(up, false)
        && fits(down, true)
}
/// Leading zeros: how often the workbook and the SELECT write one code in two ways (an example), and
/// whether two different codes of the SELECT are one number.
pub fn zeros<'a>(
    f: &Fld,
    seen: &[Seen<'a>],
    made: impl Iterator<Item = &'a Value>,
) -> (usize, Option<(&'a Value, &'a Value)>, bool) {
    if f.is == Is::Date {
        return (0, None, false);
    }
    let lead = |s: &str| {
        let t = s.trim_start_matches('-');
        t.len() > 1 && t.starts_with('0') && t.bytes().all(|b| b.is_ascii_digit())
    };
    let form = |v: &Value| show(v).trim().to_string();
    let (mut n, mut example) = (0, None);
    for s in seen.iter().filter(|s| s.ok) {
        let (a, b) = (form(s.book), form(s.made));
        if (lead(&a) || lead(&b)) && a != b {
            n += 1;
            example = example.or(Some((s.book, s.made)));
        }
    }
    let mut forms: HashMap<Key, String> = HashMap::new();
    let mut two = false;
    if n > 0 {
        for v in made.filter(|v| number(v).is_some()) {
            let t = form(v);
            let had = forms.entry(key(v)).or_insert_with(|| t.clone());
            two |= *had != t && (lead(had) || lead(&t));
        }
    }
    (n, example, two)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(i: usize) -> f64 {
        1000.0 + (i * 7919 % 9000) as f64
    }
    /// 40 open and 60 kept lines of figures; `wrong` says what the workbook holds instead.
    fn run(wrong: &[(usize, f64)]) -> Look {
        let made: Vec<Value> = (0..100).map(|i| Value::Num(at(i))).collect();
        let mut y = made.clone();
        for (i, v) in wrong {
            y[*i] = Value::Num(*v);
        }
        let f = Fld::new("QTY".into(), y.clone(), false);
        let seen: Vec<Seen> = (0..100)
            .map(|i| Seen {
                line: i,
                book: &y[i],
                made: &made[i],
                ok: agree(&y[i], &made[i], 0),
                kept: i >= 40,
                other: false,
            })
            .collect();
        look(&f, &seen, &|_| false)
    }
    fn swap(x: f64) -> f64 {
        let mut d: Vec<u8> = format!("{x}").into_bytes();
        let i = (0..d.len() - 1).find(|i| d[*i] != d[*i + 1]).unwrap();
        d.swap(i, i + 1);
        String::from_utf8(d).unwrap().parse().unwrap()
    }
    #[test]
    fn slips_of_people() {
        assert!(run(&[(45, swap(at(45))), (60, at(60) * 10.0), (80, at(79))]).slips);
        assert!(run(&[(45, swap(at(45))), (70, at(70) / 100.0), (90, at(91))]).slips);
    }
    #[test]
    fn one_other_among_three() {
        let l = run(&[(45, swap(at(45))), (60, at(60) * 10.0), (80, 3131.0)]);
        assert!(l.slips && !l.all);
        assert!(doubled(233.0, 23.0, 0));
        assert!(!doubled(231.0, 23.0, 0) && !doubled(23.0, 233.0, 0));
    }
    #[test]
    fn near_rules_are_none() {
        // equal steps, small steps, another figure, a unit on some lines, lines in a row, one bad among good
        for w in [
            vec![(45, at(45) + 9.0), (60, at(60) + 9.0), (80, at(80) + 9.0)],
            vec![(45, at(45) + 1.0), (60, at(60) - 2.0), (80, at(80) + 3.0)],
            vec![(45, 5555.0), (60, 7171.0), (80, 3131.0)],
            vec![
                (45, at(45) * 10.0),
                (60, at(60) * 10.0),
                (80, at(80) * 10.0),
            ],
            vec![
                (45, swap(at(45))),
                (46, at(46) * 10.0),
                (47, at(47) / 100.0),
            ],
            vec![(45, swap(at(45))), (60, 7171.0), (80, 3131.0)],
        ] {
            assert!(!run(&w).slips, "{w:?}");
        }
    }
    /// A column of dates, three lines a day; what the workbook says instead on some lines kept aside.
    fn dates(wrong: &[(usize, i64)], other: &[usize]) -> Look {
        let day = |i: usize| {
            NaiveDate::from_ymd_opt(2026, 3, 2).unwrap() + chrono::Days::new(i as u64 / 3)
        };
        let made: Vec<Value> = (0..100).map(|i| Value::Date(day(i))).collect();
        let mut y = made.clone();
        for (i, k) in wrong {
            y[*i] = Value::Date(day(*i) + chrono::TimeDelta::days(*k));
        }
        let f = Fld::new("D".into(), y.clone(), false);
        let seen: Vec<Seen> = (0..100)
            .map(|i| Seen {
                line: i,
                book: &y[i],
                made: &made[i],
                ok: y[i] == made[i],
                kept: i >= 60,
                other: other.contains(&i),
            })
            .collect();
        look(&f, &seen, &|_| false)
    }
    #[test]
    fn a_day_off_among_right_lines() {
        // a day more, a day less, another year
        let w = [(65, 1), (77, -1), (90, -365)];
        assert_eq!(dates(&w, &[]).explained, 3);
        assert!(dates(&w, &[]).all);
        // another date of the row says the same
        assert_eq!(dates(&w, &[77]).explained, 2);
        // always a day more is a rule
        assert_eq!(dates(&[(65, 1), (77, 1), (90, -365)], &[]).explained, 0);
        // two and three days off are no slip of a finger
        assert_eq!(dates(&[(65, 2), (77, -1), (90, 3)], &[]).explained, 1);
        // two in a row: the same, or two different ones
        assert_eq!(dates(&[(65, 1), (66, 1)], &[]).explained, 0);
    }
    #[test]
    fn dates_and_words() {
        let d = |y, m, d| Value::Date(NaiveDate::from_ymd_opt(y, m, d).unwrap());
        let f = Fld::new("D".into(), vec![d(2026, 5, 12); 30], false);
        let s = |y: &Value, x: &Value| slip(&f, y, x, &[], false, 1.0);
        assert!(s(&d(2025, 5, 12), &d(2026, 5, 12)));
        assert!(s(&d(2026, 5, 12), &d(2026, 12, 5)));
        assert!(!s(&d(2026, 5, 13), &d(2026, 5, 12)));
        assert!(!s(&d(2026, 6, 3), &d(2026, 5, 12)));
        let t = |s: &str| Value::text(s);
        assert!(s(&t("NORTH TRADRES"), &t("NORTH TRADERS")));
        assert!(!s(&t("NORTH TRADERS."), &t("NORTH TRADERS")));
        assert!(!s(&t("NORTH"), &t("NORTH TRADERS")));
        assert!(!s(&t("SOUTH STORES"), &t("NORTH TRADERS")));
    }
}
