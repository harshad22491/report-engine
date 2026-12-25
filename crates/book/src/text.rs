//! What a text means: a date in any of the ways staff write it, a number, a heading.
use chrono::{NaiveDate, NaiveDateTime};
use model::Value;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct When {
    pub y: Option<i32>,
    pub m: Option<u32>,
    pub d: Option<u32>,
    pub week: Option<u32>,
    /// `1-7 Jul`: more than one day.
    pub span: bool,
    /// `Apr 1-15`: the first and last day.
    pub days: Option<(u32, u32)>,
    /// `Mar-Apr`: the last month, when more than one; 99 for `Jul-`, which has no end yet.
    pub until: Option<u32>,
    /// Everything that is not part of the date, small letters.
    pub rest: String,
    /// Read as month/day instead of day/month.
    pub us: bool,
}
impl When {
    pub fn full(&self) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(self.y?, self.m?, self.d?)
    }
}
#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(u32, usize),
    Month(u32),
    Day,
    Word(String),
}
pub(crate) const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];
/// The months in other languages, small letters.
const TONGUES: [[&str; 12]; 10] = [
    [
        "enero",
        "febrero",
        "marzo",
        "abril",
        "mayo",
        "junio",
        "julio",
        "agosto",
        "septiembre",
        "octubre",
        "noviembre",
        "diciembre",
    ],
    [
        "janeiro",
        "fevereiro",
        "março",
        "abril",
        "maio",
        "junho",
        "julho",
        "agosto",
        "setembro",
        "outubro",
        "novembro",
        "dezembro",
    ],
    [
        "janvier",
        "février",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "août",
        "septembre",
        "octobre",
        "novembre",
        "décembre",
    ],
    [
        "januar",
        "februar",
        "märz",
        "april",
        "mai",
        "juni",
        "juli",
        "august",
        "september",
        "oktober",
        "november",
        "dezember",
    ],
    [
        "gennaio",
        "febbraio",
        "marzo",
        "aprile",
        "maggio",
        "giugno",
        "luglio",
        "agosto",
        "settembre",
        "ottobre",
        "novembre",
        "dicembre",
    ],
    [
        "januari",
        "februari",
        "maret",
        "april",
        "mei",
        "juni",
        "juli",
        "agustus",
        "september",
        "oktober",
        "november",
        "desember",
    ],
    [
        "januari",
        "februari",
        "maart",
        "april",
        "mei",
        "juni",
        "juli",
        "augustus",
        "september",
        "oktober",
        "november",
        "december",
    ],
    [
        "ocak", "şubat", "mart", "nisan", "mayıs", "haziran", "temmuz", "ağustos", "eylül", "ekim",
        "kasım", "aralık",
    ],
    [
        "enero",
        "pebrero",
        "marso",
        "abril",
        "mayo",
        "hunyo",
        "hulyo",
        "agosto",
        "setyembre",
        "oktubre",
        "nobyembre",
        "disyembre",
    ],
    [
        "styczeń",
        "luty",
        "marzec",
        "kwiecień",
        "maj",
        "czerwiec",
        "lipiec",
        "sierpień",
        "wrzesień",
        "październik",
        "listopad",
        "grudzień",
    ],
];
/// Names of months that are other words as well: they count beside numbers or alone.
const ALSO_WORDS: [&str; 9] = [
    "mars", "mart", "mai", "mei", "maj", "mayo", "luty", "ocak", "maret",
];
/// The letters without their accents, as many type them: `marco`, `fevrier`.
fn bare(w: &str) -> String {
    w.chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'ę' => 'e',
            'í' | 'î' | 'ı' => 'i',
            'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ş' | 'ś' => 's',
            'ğ' => 'g',
            'ń' => 'n',
            'ź' => 'z',
            c => c,
        })
        .collect()
}
/// How many letters of a name stand for the month: `Abr`, `Dez`.
fn short(m: &str) -> String {
    m.chars().take(3).collect()
}
fn month(w: &str) -> Option<u32> {
    if w == "sept" {
        return Some(9);
    }
    if w.len() < 3 {
        return None;
    }
    MONTHS
        .iter()
        .position(|m| *m == w || (w.len() == 3 && m.starts_with(w)))
        .map(|i| i as u32 + 1)
}
/// The month a word of another language names, `with` what stands beside it in the same text.
fn foreign(w: &str, with: Beside) -> Option<u32> {
    if w.len() < 3 {
        return None;
    }
    let plain = bare(w);
    let full = |m: &&str| *m == w || bare(m) == plain;
    let hit = TONGUES.iter().find_map(|t| t.iter().position(|m| full(&m)));
    if let Some(i) = hit {
        let doubt = ALSO_WORDS.contains(&w) || plain == "marco";
        return (!doubt || with != Beside::Words).then_some(i as u32 + 1);
    }
    let kept = match with {
        // `Set 26`, `Out 26`: short words that are others as well
        Beside::Year => true,
        Beside::Numbers => !matches!(w, "set" | "out" | "des" | "mag" | "gen" | "jui"),
        _ => false,
    };
    if !kept || w.chars().count() != 3 || w == "jui" {
        return (w == "juil" && with != Beside::Words).then_some(7);
    }
    TONGUES[..6]
        .iter()
        .find_map(|t| t.iter().position(|m| bare(&short(m)) == plain))
        .map(|i| i as u32 + 1)
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Beside {
    Nothing,
    /// One number that can only be a year.
    Year,
    Numbers,
    Words,
}
thread_local! {
    /// The language the workbook being written names its months in; `abril` is two of them.
    static TONGUE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
/// Sets the language of the months from the texts of a workbook.
pub(crate) fn learn_months<'a>(texts: impl Iterator<Item = &'a str>) {
    let mut n = [0usize; TONGUES.len() + 1];
    for t in texts {
        for w in t.to_lowercase().split(|c: char| !c.is_alphabetic()) {
            if w.len() < 3 {
                continue;
            }
            let has = |m: &[&str; 12]| m.iter().any(|m| bare(m) == bare(w));
            n[0] += has(&MONTHS) as usize;
            for (i, t) in TONGUES.iter().enumerate() {
                n[i + 1] += has(t) as usize;
            }
        }
    }
    TONGUE.set((0..n.len()).rev().max_by_key(|i| n[*i]).unwrap_or(0));
}
/// The word for month `to` where `w` stands for month `from`, in the same language and as long or short.
/// `None` when `w` does not name `from`.
pub(crate) fn month_word(w: &str, from: u32, to: u32, long: bool) -> Option<String> {
    let low = w.to_lowercase();
    let (a, b) = (from.checked_sub(1)? as usize, to.checked_sub(1)? as usize);
    let plain = bare(&low);
    let mut all = vec![&MONTHS];
    all.extend(&TONGUES);
    let mut order = vec![TONGUE.get()];
    order.extend(0..all.len());
    for k in order {
        let names = all[k];
        if low == names[a] || bare(names[a]) == plain {
            let cut = k == 0 && a == 4 && !long;
            // without accents where the old word leaves them out
            let accents = names[a] == low && names[a] != bare(names[a]) || !names[b].is_ascii();
            let to = if names[a] != low && accents {
                bare(names[b])
            } else {
                names[b].to_string()
            };
            return Some(if cut { short(&to) } else { to });
        }
        let brief = low.chars().count() == 3 && bare(&short(names[a])) == plain;
        if brief {
            return Some(short(names[b]));
        }
    }
    (low == "sept" && from == 9).then(|| short(MONTHS[b]))
}
pub(crate) fn weekday(w: &str) -> Option<u32> {
    let w = w.trim().trim_end_matches('.').to_lowercase();
    [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ]
    .iter()
    .position(|d| *d == w || (w.len() >= 3 && w.len() <= 5 && d.starts_with(&w)))
    .map(|i| i as u32)
}
/// What else a text holds than the word from `a` to `b`.
fn beside(cs: &[char], a: usize, b: usize) -> Beside {
    let rest: String = cs[..a].iter().chain(&[' ']).chain(&cs[b..]).collect();
    let words: Vec<&str> = rest
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !matches!(*w, "de" | "del" | "di"))
        .collect();
    let digits = |w: &str| w.chars().all(|c| c.is_ascii_digit());
    match words.as_slice() {
        [] => Beside::Nothing,
        [w] if digits(w)
            && w.parse()
                .is_ok_and(|n: u32| year(n, w.len()).is_some() && n > 19) =>
        {
            Beside::Year
        }
        w if w.iter().all(|w| digits(w)) => Beside::Numbers,
        _ => Beside::Words,
    }
}
/// Tokens, each with the separator text in front of it.
fn tokens(s: &str) -> Vec<(String, Tok)> {
    let low = s.to_lowercase();
    let mut out: Vec<(String, Tok)> = vec![];
    let mut sep = String::new();
    let cs: Vec<char> = low.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let j0 = i;
        if cs[i].is_ascii_digit() {
            while i < cs.len() && cs[i].is_ascii_digit() {
                i += 1
            }
            let t: String = cs[j0..i].iter().collect();
            out.push((
                std::mem::take(&mut sep),
                t.parse()
                    .map(|n| Tok::Num(n, t.len()))
                    .unwrap_or(Tok::Word(t)),
            ));
        } else if cs[i].is_alphabetic() {
            while i < cs.len() && cs[i].is_alphabetic() {
                i += 1
            }
            let t: String = cs[j0..i].iter().collect();
            if matches!(t.as_str(), "st" | "nd" | "rd" | "th")
                && sep.is_empty()
                && matches!(out.last(), Some((_, Tok::Num(..))))
            {
                continue;
            }
            let k = month(&t)
                .or_else(|| foreign(&t, beside(&cs, j0, i)))
                .map(Tok::Month)
                .or(weekday(&t).map(|_| Tok::Day))
                .unwrap_or(Tok::Word(t));
            out.push((std::mem::take(&mut sep), k));
        } else {
            sep.push(cs[i]);
            i += 1;
        }
    }
    out
}
pub(crate) fn year(n: u32, len: usize) -> Option<i32> {
    match len {
        4 if (1950..2100).contains(&n) => Some(n as i32),
        2 => Some(if n < 80 {
            2000 + n as i32
        } else {
            1900 + n as i32
        }),
        _ => None,
    }
}
fn day(n: u32, len: usize) -> Option<u32> {
    (len <= 2 && (1..=31).contains(&n)).then_some(n)
}
fn mon(n: u32, len: usize) -> Option<u32> {
    (len <= 2 && (1..=12).contains(&n)).then_some(n)
}
/// Every way to read the text as a date or period, the likeliest first.
pub(crate) fn readings(s: &str) -> Vec<When> {
    if s.len() > 120 {
        return vec![];
    }
    let mut t = tokens(s);
    if t.iter()
        .any(|x| matches!(x.1, Tok::Num(..) | Tok::Month(_)))
    {
        // the name of the weekday adds nothing
        t.retain(|x| x.1 != Tok::Day);
    }
    // `15 de abril de 2026`
    let of = |x: &Tok| matches!(x, Tok::Word(w) if matches!(w.as_str(), "de" | "del"));
    for i in (1..t.len().saturating_sub(1)).rev() {
        let date = |x: &Tok| matches!(x, Tok::Num(..) | Tok::Month(_));
        if of(&t[i].1) && date(&t[i - 1].1) && date(&t[i + 1].1) {
            t.remove(i);
        }
    }
    let mut out: Vec<When> = vec![];
    let word = |x: &Tok| match x {
        Tok::Num(n, l) => format!("{n:0l$}"),
        Tok::Month(m) => MONTHS[*m as usize - 1][..3].to_string(),
        Tok::Day => "day".into(),
        Tok::Word(w) => w.clone(),
    };
    let rest = |from: usize, to: usize| {
        t.iter()
            .enumerate()
            .filter(|(i, _)| *i < from || *i >= to)
            .map(|(_, x)| word(&x.1))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let when = |y, m, d, from, to| When {
        y,
        m,
        d,
        rest: rest(from, to),
        ..Default::default()
    };
    let sep_ok = |i: usize| {
        t.get(i)
            .is_some_and(|x| matches!(x.0.trim(), "" | "-" | "/" | "." | "," | "'" | "–" | "’"))
    };
    // longest patterns first, at the first place they fit
    for n in [3usize, 2, 1] {
        for i in 0..t.len().saturating_sub(n - 1) {
            if (i + 1..i + n).any(|k| !sep_ok(k)) {
                continue;
            }
            let e = i + n;
            match &t[i..e] {
                [(_, Tok::Num(a, la)), (s1, Tok::Num(b, lb)), (s2, Tok::Num(c, lc))]
                    if s1.trim() == s2.trim() && !s1.is_empty() =>
                {
                    if let (4, Some(y), Some(m), Some(d)) =
                        (*la, year(*a, *la), mon(*b, *lb), day(*c, *lc))
                    {
                        out.push(when(Some(y), Some(m), Some(d), i, e));
                    }
                    if let Some(y) = year(*c, *lc) {
                        if let (Some(d), Some(m)) = (day(*a, *la), mon(*b, *lb)) {
                            out.push(when(Some(y), Some(m), Some(d), i, e));
                        }
                        if let (Some(m), Some(d)) = (mon(*a, *la), day(*b, *lb)) {
                            out.push(When {
                                us: true,
                                ..when(Some(y), Some(m), Some(d), i, e)
                            });
                        }
                    }
                }
                [(_, Tok::Num(a, la)), (_, Tok::Month(m)), (_, Tok::Num(c, lc))] => {
                    if let (Some(d), Some(y)) = (day(*a, *la), year(*c, *lc)) {
                        out.push(when(Some(y), Some(*m), Some(d), i, e));
                    }
                }
                [(_, Tok::Month(m)), (_, Tok::Num(b, lb)), (s2, Tok::Num(c, lc))] => {
                    let one = day(*b, *lb)
                        .zip(year(*c, *lc))
                        .map(|(d, y)| when(Some(y), Some(*m), Some(d), i, e));
                    // `Apr 1-15`: the first half of April, unless the sheets around it say 2015
                    let half = day(*b, *lb)
                        .zip(day(*c, *lc))
                        .filter(|(a, b)| a < b && matches!(s2.trim(), "-" | "–"))
                        .map(|(d, to)| {
                            let y = t.get(e).and_then(|x| match x.1 {
                                Tok::Num(n, l) => year(n, l),
                                _ => None,
                            });
                            When {
                                span: true,
                                days: Some((d, to)),
                                ..when(y, Some(*m), Some(d), i, e + y.is_some() as usize)
                            }
                        });
                    let spaced = t[i + 1].0.contains(' ');
                    out.extend(
                        if spaced { [half, one] } else { [one, half] }
                            .into_iter()
                            .flatten(),
                    );
                }
                [(_, Tok::Num(a, la)), (_, Tok::Num(b, lb)), (_, Tok::Month(m))] if a < b => {
                    if let (Some(d), Some(to)) = (day(*a, *la), day(*b, *lb)) {
                        let y = t.get(e).and_then(|x| {
                            if let Tok::Num(n, l) = x.1 {
                                year(n, l)
                            } else {
                                None
                            }
                        });
                        out.push(When {
                            span: true,
                            days: Some((d, to)),
                            ..when(y, Some(*m), Some(d), i, e + y.is_some() as usize)
                        });
                    }
                }
                [(_, Tok::Num(a, la)), (_, Tok::Month(m))] => {
                    if let Some(d) = day(*a, *la) {
                        out.push(when(None, Some(*m), Some(d), i, e));
                    }
                    if a == m && *la == 2 {
                        out.push(when(None, Some(*m), None, i, e));
                    }
                    if let Some(y) = year(*a, *la).filter(|_| *la == 4 || *a >= 20) {
                        out.push(when(Some(y), Some(*m), None, i, e));
                    }
                }
                [(_, Tok::Month(m)), (_, Tok::Num(b, lb))] => {
                    let y = year(*b, *lb)
                        .filter(|_| *lb == 4 || *b >= 15)
                        .map(|y| when(Some(y), Some(*m), None, i, e));
                    let d = day(*b, *lb).map(|d| when(None, Some(*m), Some(d), i, e));
                    let late = *b >= 20;
                    out.extend(if late { [y, d] } else { [d, y] }.into_iter().flatten());
                }
                [(_, Tok::Num(a, la)), (s1, Tok::Num(b, lb))] if !s1.trim().is_empty() => {
                    let fy = (a + 1) % 100 == *b && *lb == 2 && (*la == 4 || *a > 12);
                    if fy {
                        // 2026-27: a book year, April to March
                        out.push(When {
                            rest: format!("{} fy{}", rest(i, e), year(*a, *la).unwrap_or(0))
                                .trim()
                                .to_string(),
                            ..Default::default()
                        });
                    } else {
                        if let (4, Some(y), Some(m)) = (*lb, year(*b, *lb), mon(*a, *la)) {
                            out.push(when(Some(y), Some(m), None, i, e));
                        }
                        if let (4, Some(y), Some(m)) = (*la, year(*a, *la), mon(*b, *lb)) {
                            out.push(when(Some(y), Some(m), None, i, e));
                        }
                        if let (Some(d), Some(m)) = (day(*a, *la), mon(*b, *lb)) {
                            out.push(when(None, Some(m), Some(d), i, e));
                        }
                        if let (Some(m), Some(d)) = (mon(*a, *la), day(*b, *lb)) {
                            out.push(When {
                                us: true,
                                ..when(None, Some(m), Some(d), i, e)
                            });
                        }
                        if let (Some(m), 2, true) = (mon(*a, *la), *lb, (20..60).contains(b)) {
                            out.push(when(year(*b, 2), Some(m), None, i, e));
                        }
                    }
                }
                [(_, Tok::Word(w)), (_, Tok::Num(b, lb))]
                    if matches!(w.as_str(), "week" | "wk" | "w") && *b < 54 && *lb < 3 =>
                {
                    let mut w = readings(&rest(i, e)).into_iter().next().unwrap_or_default();
                    w.week = Some(*b);
                    if w.m.is_none() {
                        w.rest = rest(i, e);
                    }
                    out.insert(0, w);
                }
                [(_, Tok::Month(m)), (s1, Tok::Month(b))]
                    if (*b + 12 - *m) % 12 <= 6
                        && b != m
                        && matches!(s1.trim(), "-" | "–" | "/" | "&") =>
                {
                    let y = t.get(e).and_then(|x| match x.1 {
                        Tok::Num(n, l) => year(n, l),
                        _ => None,
                    });
                    out.push(When {
                        until: Some(*b),
                        ..when(y, Some(*m), None, i, e + y.is_some() as usize)
                    });
                }
                [(_, Tok::Month(m))] => out.push(When {
                    until: (t.len() == 1 && s.trim_end().ends_with(['-', '–'])).then_some(99),
                    ..when(None, Some(*m), None, i, e)
                }),
                [(_, Tok::Num(a, 8))] => {
                    let (y, m, d) = (a / 10000, a / 100 % 100, a % 100);
                    let (d2, m2, y2) = (a / 1_000_000, a / 10_000 % 100, a % 10_000);
                    for (y, m, d) in [(y, m, d), (y2, m2, d2)] {
                        if (1990..2100).contains(&y)
                            && NaiveDate::from_ymd_opt(y as i32, m, d).is_some()
                        {
                            out.push(when(Some(y as i32), Some(m), Some(d), i, e));
                        }
                    }
                }
                [(_, Tok::Num(a, 4))] if (2000..2100).contains(a) => {
                    out.push(when(Some(*a as i32), None, None, i, e))
                }
                [(_, Tok::Num(a, la))] => {
                    let r = rest(i, e);
                    if let (Some(d), true) = (
                        day(*a, *la),
                        matches!(r.as_str(), "" | "day" | "d" | "date" | "dt"),
                    ) {
                        out.push(When {
                            d: Some(d),
                            ..Default::default()
                        });
                    }
                }
                _ => {}
            }
        }
    }
    out.retain(|w| match (w.y, w.m, w.d) {
        (y, Some(m), Some(d)) => NaiveDate::from_ymd_opt(y.unwrap_or(2024), m, d).is_some(),
        _ => true,
    });
    // a second date after the first one: a range of days
    for w in &mut out {
        if w.d.is_some() && w.m.is_some() && !w.rest.is_empty() {
            let r = readings(&w.rest);
            if let Some(r) = r.first().filter(|r| r.d.is_some() && r.m.is_some()) {
                w.span = true;
                w.y = w.y.or(r.y);
                w.rest = r.rest.clone();
            }
        }
        if w.span || w.week.is_some() {
            w.rest = w
                .rest
                .split(' ')
                .filter(|x| !matches!(*x, "to" | "till" | "from" | "week"))
                .collect::<Vec<_>>()
                .join(" ");
        }
    }
    out
}
/// `2026-27`, `FY 26-27`: the calendar year its April falls in.
pub(crate) fn book_year(s: &str) -> Option<i32> {
    readings(s).iter().find_map(|w| {
        w.rest
            .split(' ')
            .find_map(|x| x.strip_prefix("fy")?.parse().ok())
            .filter(|y: &i32| *y > 1900)
    })
}
/// The whole text is one full date. `us`: month first.
pub(crate) fn full_date(s: &str, us: bool) -> Option<Value> {
    let s = s.trim();
    if s.len() < 6 || s.len() > 32 || !s.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    if let Some(v) = iso(s) {
        return Some(v);
    }
    // a time behind the date
    let (day, time) = match s.find(':') {
        Some(i) => {
            let cut = s[..i].trim_end_matches(|c: char| c.is_ascii_digit()).len();
            (
                s[..cut].trim_end_matches(|c: char| c == ',' || c == ' '),
                Some(clock(&s[cut..])?),
            )
        }
        None => (s, None),
    };
    let r = readings(day);
    let all: Vec<&When> = r
        .iter()
        .filter(|w| w.rest.is_empty() && !w.span && w.week.is_none() && w.full().is_some())
        .collect();
    let w = all.iter().find(|w| w.us == us).or(all.first())?;
    // plain long numbers are codes, not dates
    if day.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let d = w.full()?;
    Some(match time {
        Some(t) => Value::DateTime(d.and_time(t)),
        None => Value::Date(d),
    })
}
/// Whether the text is a date only when read one way: `Some(true)` month first, `Some(false)` day first.
pub(crate) fn order_proof(s: &str) -> Option<bool> {
    let r = readings(s.split_whitespace().next()?);
    let n: Vec<bool> = r
        .iter()
        .filter(|w| w.rest.is_empty() && w.full().is_some())
        .map(|w| w.us)
        .collect();
    match n.as_slice() {
        [one]
            if tokens(s).iter().take(3).all(|t| {
                matches!(t.1, Tok::Num(_, l) if l != 4) || matches!(t.1, Tok::Num(..))
            }) =>
        {
            Some(*one)
        }
        _ => None,
    }
}
fn clock(s: &str) -> Option<chrono::NaiveTime> {
    let low = s.trim().to_lowercase();
    let pm = low.ends_with("pm");
    let core = low.trim_end_matches("am").trim_end_matches("pm").trim();
    let v: Vec<u32> = core
        .split(':')
        .map(|x| x.split('.').next().unwrap_or("").parse().ok())
        .collect::<Option<_>>()?;
    let h = *v.first()?;
    let h = if pm && h < 12 {
        h + 12
    } else if low.ends_with("am") && h == 12 {
        0
    } else {
        h
    };
    chrono::NaiveTime::from_hms_opt(h, *v.get(1)?, v.get(2).copied().unwrap_or(0))
}
pub(crate) fn is_clock(s: &str) -> bool {
    s.len() <= 11 && s.contains(':') && clock(s).is_some()
}
pub(crate) fn iso(s: &str) -> Option<Value> {
    let b = s.as_bytes();
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let d = NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()?;
    if s.len() == 10 {
        return Some(Value::Date(d));
    }
    let t = s.get(11..)?.trim_end_matches('Z');
    let t = NaiveDateTime::parse_from_str(&format!("{d} {t}"), "%Y-%m-%d %H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(&format!("{d} {t}"), "%Y-%m-%d %H:%M"))
        .ok()?;
    Some(if t.time() == chrono::NaiveTime::MIN {
        Value::Date(d)
    } else {
        Value::DateTime(t)
    })
}
/// `1,234.50`, `(12)`, `75%`, `₹ 1,200/-`. The flag says a percent sign was there.
pub(crate) fn number(s: &str) -> Option<(f64, bool)> {
    let mut t = s.trim().trim_end_matches("/-").trim();
    if t.is_empty() || t.len() > 24 || !t.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let percent = t.ends_with('%');
    t = t.trim_end_matches('%').trim();
    let mut neg = false;
    if let Some(x) = t.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
        neg = true;
        t = x;
    }
    for p in ["₹", "$", "€", "£", "Rs.", "Rs", "rs.", "RS.", "RS", "INR"] {
        t = t.strip_prefix(p).unwrap_or(t).trim_start();
    }
    if let Some(x) = t.strip_prefix('-') {
        neg = !neg;
        t = x;
    } else if let Some(x) = t.strip_prefix('+') {
        t = x;
    }
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    if whole.contains(',') {
        let g: Vec<&str> = whole.split(',').collect();
        let n = g.len();
        let ok = g.iter().enumerate().all(|(i, x)| {
            x.bytes().all(|b| b.is_ascii_digit())
                && if i == 0 {
                    (1..=3).contains(&x.len())
                } else if i == n - 1 {
                    x.len() == 3
                } else {
                    x.len() == 2 || x.len() == 3
                }
        });
        if !ok {
            return None;
        }
    }
    if !whole
        .bytes()
        .chain(frac.bytes())
        .all(|b| b.is_ascii_digit() || b == b',')
        || frac.contains(',')
        || (whole.is_empty() && frac.is_empty())
    {
        return None;
    }
    let v: f64 = t.replace(',', "").parse().ok()?;
    let v = if percent { v / 100.0 } else { v };
    Some((if neg { -v } else { v }, percent))
}
/// `0012`: a code, never a number.
pub(crate) fn zero_code(s: &str) -> bool {
    let t = s.trim();
    t.len() > 1 && t.starts_with('0') && t.bytes().all(|b| b.is_ascii_digit())
}
/// The ways people write "nothing".
pub(crate) fn nothing(s: &str) -> bool {
    let t = s.trim();
    t.is_empty()
        || t.chars().all(|c| "-–—.*_".contains(c))
        || matches!(
            t.to_ascii_lowercase().as_str(),
            "nil" | "n/a" | "na" | "n.a." | "n.a" | "none" | "null" | "x" | "xx"
        )
        || error(t)
}
pub(crate) fn error(t: &str) -> bool {
    t.starts_with('#')
        && matches!(
            t,
            "#N/A"
                | "#REF!"
                | "#VALUE!"
                | "#DIV/0!"
                | "#NAME?"
                | "#NUM!"
                | "#NULL!"
                | "#SPILL!"
                | "#CALC!"
                | "#GETTING_DATA"
        )
}
/// A row label that means a sum or a carried figure. 2: nothing but that; 1: together with other words.
pub(crate) fn total(s: &str) -> u8 {
    let low = s.trim().to_lowercase();
    if low.len() > 60 {
        return 0;
    }
    let words: Vec<&str> = low
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return 0;
    }
    let is = |w: &str| {
        matches!(
            w,
            "total" | "totals" | "subtotal" | "gtotal" | "ttl" | "tot" | "sum"
        )
    };
    let helper = |w: &str| {
        matches!(
            w,
            "grand"
                | "sub"
                | "g"
                | "net"
                | "page"
                | "day"
                | "daily"
                | "month"
                | "monthly"
                | "week"
                | "weekly"
                | "the"
                | "of"
                | "for"
                | "all"
                | "gross"
                | "final"
                | "overall"
                | "running"
                | "till"
                | "date"
                | "rs"
                | "qty"
                | "amount"
                | "todays"
                | "today"
                | "s"
        )
    };
    if words.iter().any(|w| is(w)) && words.iter().all(|w| is(w) || helper(w)) {
        return 2;
    }
    // `TOTAL FOR JUNE 2026`, `Total 01/06/2026 to 30/06/2026`: the sum of a period
    let time = |w: &str| {
        month(w).is_some()
            || weekday(w).is_some()
            || w == "to"
            || w.len() <= 4 && w.chars().all(|c| c.is_ascii_digit())
    };
    if words.iter().take(3).any(|w| is(w))
        && words.iter().any(|w| time(w))
        && words.iter().all(|w| is(w) || helper(w) || time(w))
    {
        return 2;
    }
    if matches!(
        words.as_slice(),
        ["opening" | "closing", "balance" | "stock"] | ["brought" | "carried", "forward"]
    ) {
        return 2;
    }
    if matches!(
        words.as_slice(),
        ["average"]
            | ["avg"]
            | ["opening"]
            | ["closing"]
            | ["b", "f"]
            | ["c", "f"]
            | ["bf"]
            | ["cf"]
            | ["count"]
            | ["min"]
            | ["max"]
            | ["balance"]
            | ["difference"]
            | ["diff"]
    ) {
        return 1;
    }
    (is(words[0]) || is(words[words.len() - 1])) as u8
}

/// Letters and digits only, small.
pub(crate) fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || *c == '%')
        .flat_map(|c| c.to_lowercase())
        .collect()
}
fn canon(s: &str) -> Vec<String> {
    let low = s.to_lowercase().replace('#', " no ");
    low.split(|c: char| !c.is_alphanumeric() && c != '%')
        .filter(|w| !w.is_empty() && !matches!(*w, "the" | "of" | "in" | "and"))
        .map(|w| {
            match w {
                "quantity" | "qnty" | "qnt" => "qty",
                "number" | "num" | "nos" | "nr" => "no",
                "amount" => "amt",
                "weight" | "wgt" => "wt",
                "date" => "dt",
                "pieces" | "piece" | "pc" => "pcs",
                "customer" => "cust",
                "description" => "desc",
                "recd" | "received" | "rec" => "rcvd",
                "balance" => "bal",
                "serial" | "s" => "sr",
                "remarks" => "remark",
                "department" => "dept",
                "percent" | "percentage" | "pct" => "%",
                "machine" => "mc",
                "invoice" => "inv",
                "receipt" => "rcpt",
                "total" => "tot",
                "vehicle" => "veh",
                "purity" => "pur",
                w => w,
            }
            .to_string()
        })
        .collect()
}
fn distance(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut diag = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let old = row[j];
            row[j] = (row[j] + 1)
                .min(row[j - 1] + 1)
                .min(diag + (a[i - 1] != b[j - 1]) as usize);
            diag = old;
        }
    }
    row[b.len()]
}
/// 1: the same heading; above 0.75: the same written a little differently.
pub(crate) fn alike(a: &str, b: &str) -> f64 {
    let (na, nb) = (norm(a), norm(b));
    if na == nb {
        return 1.0;
    }
    let (ca, cb) = (canon(a), canon(b));
    if !ca.is_empty() && ca.concat() == cb.concat() {
        return 0.98;
    }
    let digits = |s: &str| s.chars().filter(|c| c.is_ascii_digit()).collect::<String>();
    if na.is_empty() || nb.is_empty() || digits(&na) != digits(&nb) {
        return 0.0;
    }
    let one = |x: &str, y: &str| {
        let (x, y): (Vec<char>, Vec<char>) = (x.chars().collect(), y.chars().collect());
        if x == y {
            return 1.0;
        }
        let (few, many) = if x.len() < y.len() {
            (&x, &y)
        } else {
            (&y, &x)
        };
        // cut short: CUST, CUSTOMER
        if few.len() >= 3 && many.starts_with(few) {
            return 0.85;
        }
        let r = 1.0 - distance(&x, &y) as f64 / many.len() as f64;
        if few.len() <= 4 {
            r * 0.6
        } else {
            r
        }
    };
    if ca.len() == cb.len() {
        // one word cut to its first letter: R/OFF, ROUND OFF
        let initial = |x: &str, y: &str| {
            (x.len() == 1 && y.starts_with(x)) || (y.len() == 1 && x.starts_with(y))
        };
        if ca.len() > 1 && ca.iter().zip(&cb).all(|(x, y)| x == y || initial(x, y)) {
            return 0.7;
        }
        return ca
            .iter()
            .zip(&cb)
            .map(|(x, y)| one(x, y))
            .fold(1.0, f64::min);
    }
    let (few, many) = if ca.len() < cb.len() {
        (&ca, &cb)
    } else {
        (&cb, &ca)
    };
    let joined = one(&ca.concat(), &cb.concat());
    let joined = if joined >= 0.88 && few.concat().len() >= 8 {
        joined
    } else {
        joined * 0.7
    };
    if !few.is_empty() && few.iter().all(|w| many.contains(w)) && few.concat().len() >= 3 {
        joined.max(0.7)
    } else {
        joined
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn one(s: &str) -> (Option<i32>, Option<u32>, Option<u32>, String) {
        let w = readings(s).into_iter().next().unwrap_or_default();
        (w.y, w.m, w.d, w.rest)
    }
    #[test]
    fn dates() {
        let r = String::new;
        assert_eq!(one("14/07/2026"), (Some(2026), Some(7), Some(14), r()));
        assert_eq!(one("Mon 14 Jul"), (None, Some(7), Some(14), r()));
        assert_eq!(one("14th July '26"), (Some(2026), Some(7), Some(14), r()));
        assert_eq!(one("Day 14"), (None, None, Some(14), r()));
        assert_eq!(one("14/07"), (None, Some(7), Some(14), r()));
        assert_eq!(one("JUL-26"), (Some(2026), Some(7), None, r()));
        assert_eq!(one("Jul 5"), (None, Some(7), Some(5), r()));
        assert_eq!(
            one("Dispatch July 2026"),
            (Some(2026), Some(7), None, "dispatch".into())
        );
        assert_eq!(
            one("Status 14.07.26"),
            (Some(2026), Some(7), Some(14), "status".into())
        );
        assert_eq!(readings("Week 27")[0].week, Some(27));
        assert!(readings("1-7 Jul")[0].span);
        assert!(readings("01-07-26 to 07-07-26")[0].span);
        assert_eq!(book_year("Stock 2026-27"), Some(2026));
        assert_eq!(
            full_date("13/07/2026 14:30", false).map(|v| v.as_date().is_some()),
            Some(true)
        );
        assert_eq!(full_date("20260714", false), None);
        assert_eq!(order_proof("13/07/2026"), Some(false));
        assert_eq!(order_proof("07/13/2026"), Some(true));
        assert_eq!(order_proof("07/08/2026"), None);
    }
    #[test]
    fn numbers() {
        assert_eq!(number("1,23,456.50"), Some((123456.5, false)));
        assert_eq!(number("(12)"), Some((-12.0, false)));
        assert_eq!(number("75%"), Some((0.75, true)));
        assert_eq!(number("₹ 1,200/-"), Some((1200.0, false)));
        assert_eq!(number("12-4"), None);
        assert_eq!(number("A1"), None);
        assert!(
            alike("QTY", "Quantity") > 0.9
                && alike("RATE 1", "RATE 2") < 0.1
                && alike("DATE", "RATE") < 0.78
        );
        assert_eq!(
            (
                total("Grand Total"),
                total("TOTAL GOLD"),
                total("Total Care Ltd"),
                total("Gold")
            ),
            (2, 1, 1, 0)
        );
    }
}
