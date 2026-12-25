//! Personal text replaced by made-up words before anything is shown.
//!
//! It works word by word: every word of a personal column gets one made-up word for good, so
//! `Mr. Ravi Rao` and `RAVI RAO` still look alike, tables still join and pieces of text can still be
//! followed. Whatever text turns up that is in no harmless column is masked as well (a remark in a
//! workbook, half a name cut out by a SELECT). What the analyst writes with made-up words is turned
//! back before it reaches the database.
use crate::work::Private;
use find::cell::show;
use model::{Database, Kind, Value};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Words nobody is recognised by. Shown even when they stand in a personal column.
#[rustfmt::skip]
const PLAIN: &[&str] = &[
    "mr", "mrs", "miss", "master", "baby", "smt", "shri", "sri", "prof", "and", "the", "for", "ltd", "pvt", "llp", "inc", "company",
    "limited", "private", "yes", "not", "nil", "none", "null", "total", "cash", "credit", "debit", "card", "bank",
    "open", "close", "closed", "paid", "pending", "cancel", "cancelled", "return", "returned", "sale", "sales",
    "purchase", "issue", "receipt", "payment", "journal", "contra", "opening", "closing", "self", "direct", "own",
    "male", "female", "pcs", "nos", "box", "bag", "bags", "kgs", "gms", "mtr", "ltr", "doz", "set", "day", "days",
    "month", "date", "old", "new", "free", "sheet",
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "sept", "oct", "nov", "dec", "january", "february",
    "march", "april", "june", "july", "august", "september", "october", "november", "december", "mon", "tue", "wed",
    "thu", "fri", "sat", "sun", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday",
];
/// Parts of a column name that say: about a person or a firm.
#[rustfmt::skip]
const HINTS: &[&str] = &[
    "name", "nm", "party", "customer", "cust", "client", "buyer", "supplier", "supp", "vendor", "patient", "driver",
    "doctor", "doc", "broker", "agent", "salesman", "person", "emp", "employee", "staff", "worker", "operator", "user", "contact",
    "attn", "addr", "address", "street", "city", "town", "phone", "mobile", "mob", "tel", "fax", "email", "mail",
    "gst", "gstin", "gstn", "pan", "aadhar", "aadhaar", "licence", "license", "remark", "remarks", "narr", "narration",
    "note", "notes", "comment", "comments", "diag", "diagnosis", "father", "husband", "title", "owner", "bank", "account", "ledger",
];
const PHONE: &[&str] = &[
    "phone", "mobile", "mob", "tel", "fax", "cell", "aadhar", "aadhaar", "pan", "licence",
    "license",
];

#[derive(Default, Serialize, Deserialize)]
struct Kept {
    /// word as it stands in the data -> made-up word
    to: HashMap<String, String>,
    /// words (small letters) of harmless columns
    shown: HashSet<String>,
    /// words (small letters) and long digits of personal columns
    secret: HashSet<String>,
}
#[derive(Default)]
pub struct Mask {
    pub on: bool,
    /// Amounts are multiplied by this before they are shown.
    pub factor: Option<f64>,
    key: u64,
    k: Kept,
    back: HashMap<String, String>,
    changed: bool,
}

/// `CustNm`, `cust_nm`, `strCustName` -> words in small letters.
pub fn parts(name: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let c: Vec<char> = name.chars().collect();
    for i in 0..c.len() {
        if !c[i].is_alphanumeric() {
            out.push(String::new());
            continue;
        }
        let hump = c[i].is_uppercase()
            && i > 0
            && (c[i - 1].is_lowercase() || c.get(i + 1).is_some_and(|n| n.is_lowercase()));
        if hump {
            out.push(String::new());
        }
        out.last_mut().unwrap().extend(c[i].to_lowercase());
    }
    out.retain(|p| !p.is_empty());
    out
}
fn hinted(name: &str, by: &[&str]) -> bool {
    parts(name).iter().any(|p| {
        by.contains(&p.as_str())
            || ["name", "phone", "mobile", "addr", "email"]
                .iter()
                .any(|h| p.len() > h.len() && (p.ends_with(h) || p.starts_with(h)))
    })
}
#[derive(Clone, Copy, PartialEq)]
enum Run {
    Letters,
    Digits,
    /// Letters and digits of a tax number.
    Tax,
    Other,
}
fn runs(s: &str) -> Vec<(Run, &str)> {
    let kind = |c: char| {
        if c.is_ascii_digit() {
            Run::Digits
        } else if c.is_alphabetic() || !c.is_ascii() && !c.is_whitespace() && c != '\u{a0}' {
            Run::Letters
        } else {
            Run::Other
        }
    };
    let mut out: Vec<(Run, &str)> = vec![];
    let mut a = 0;
    let mut at = s.char_indices().peekable();
    while let Some((i, c)) = at.next() {
        let end = i + c.len_utf8();
        if at.peek().is_none_or(|n| kind(n.1) != kind(c)) {
            out.push((kind(c), &s[a..end]));
            a = end;
        }
    }
    // 27ABCDE1234F1Z5 and ABCDE1234F: found by their shape
    let shape: Vec<usize> = out.iter().map(|r| r.1.len()).collect();
    let mut i = 0;
    while i < out.len() {
        let letters =
            |j: usize, n: usize| out.get(j).is_some_and(|r| r.0 == Run::Letters) && shape[j] == n;
        let digits =
            |j: usize, n: usize| out.get(j).is_some_and(|r| r.0 == Run::Digits) && shape[j] == n;
        if letters(i, 5) && digits(i + 1, 4) && out.get(i + 2).is_some_and(|r| r.0 == Run::Letters)
        {
            let from = if i > 0 && digits(i - 1, 2) { i - 1 } else { i };
            let mut to = i + 2;
            while from < i && to + 1 < out.len() && out[to + 1].0 != Run::Other {
                to += 1;
            }
            let start = out[from].1.as_ptr() as usize - s.as_ptr() as usize;
            let len: usize = shape[from..=to].iter().sum();
            out.splice(from..=to, [(Run::Tax, &s[start..start + len])]);
            return out; // one per text is enough
        }
        i += 1;
    }
    out
}

impl Mask {
    pub fn off() -> Mask {
        Mask::default()
    }
    pub fn load(p: &Private, kept: Option<Vec<u8>>) -> Mask {
        let k: Kept = kept
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Mask {
            on: p.mask,
            // between 2 and 9, with a tail that no rounding gives back
            factor: p
                .scale
                .then(|| 2.0 + (p.secret % 700_001) as f64 / 100_000.0),
            key: p.secret,
            back: k.to.iter().map(|(a, b)| (b.clone(), a.clone())).collect(),
            k,
            changed: false,
        }
    }
    /// What has to be kept for next time, if anything is new.
    pub fn save(&mut self) -> Option<Vec<u8>> {
        std::mem::take(&mut self.changed).then(|| serde_json::to_vec(&self.k).unwrap_or_default())
    }
    /// Decides per text column of the database; returns those that stay readable, for a person to check.
    pub fn learn(
        &mut self,
        db: &Database,
        show_too: &[String],
        hide_too: &[String],
    ) -> Vec<String> {
        let named = |l: &[String], t: &str, c: &str| {
            let full = format!("{t}.{c}").to_lowercase();
            l.iter().any(|x| {
                full == x.to_lowercase()
                    || full.ends_with(&format!(".{}", x.to_lowercase()))
                    || t.eq_ignore_ascii_case(x)
            })
        };
        let mut open = vec![];
        for t in &db.tables {
            for c in &t.columns {
                let long_numbers = hinted(&c.name, PHONE);
                if c.kind != Kind::Text && !long_numbers {
                    continue;
                }
                let mut seen: HashSet<String> = HashSet::new();
                for v in &c.cells {
                    if !v.is_blank() {
                        seen.insert(show(v));
                    }
                }
                let wordy = seen
                    .iter()
                    .filter(|s| {
                        !s.bytes().any(|b| b.is_ascii_digit())
                            && runs(s)
                                .iter()
                                .any(|r| r.0 == Run::Letters && r.1.chars().count() >= 3)
                    })
                    .count();
                let guess = hinted(&c.name, HINTS) || seen.len() > 30 && wordy * 2 > seen.len();
                let personal = named(hide_too, &t.name, &c.name)
                    || guess && !named(show_too, &t.name, &c.name);
                if !personal && wordy > 0 {
                    open.push(format!("{}.{}", t.name, c.name));
                }
                for s in &seen {
                    for (k, r) in runs(s) {
                        let w = r.to_lowercase();
                        match k {
                            Run::Letters if personal => self.k.secret.insert(w),
                            Run::Letters => self.k.shown.insert(w),
                            Run::Digits if long_numbers && r.len() >= 6 => self.k.secret.insert(w),
                            _ => false,
                        };
                    }
                }
            }
        }
        self.changed = true;
        open
    }
    fn hash(&self, w: &str, salt: u64) -> u64 {
        // SipHash with a secret start
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.key, salt, w).hash(&mut h);
        h.finish()
    }
    fn token(&mut self, k: Run, w: &str) -> String {
        if let Some(t) = self.k.to.get(w) {
            return t.clone();
        }
        let low = w.to_lowercase();
        let mut salt = 0;
        let t = loop {
            let mut h = self.hash(&low, salt);
            let t = if k == Run::Digits {
                let mut s = String::new();
                for i in 0..w.len() {
                    if i % 12 == 0 && i > 0 {
                        h = self.hash(&low, salt + 1000 + i as u64);
                    }
                    let d = if i == 0 { 1 + h % 9 } else { h % 10 };
                    s.push((b'0' + d as u8) as char);
                    h /= 10;
                }
                s
            } else {
                const C: &[u8] = b"bdfgklmnprstvz";
                const V: &[u8] = b"aeiou";
                let mut s = String::from("x");
                for _ in 0..3 + salt.min(3) {
                    s.push(V[(h % 5) as usize] as char);
                    h /= 5;
                    s.push(C[(h % 14) as usize] as char);
                    h /= 14;
                }
                let up = |c: char| c.is_uppercase();
                if k == Run::Tax || w.chars().count() > 1 && !w.chars().any(char::is_lowercase) {
                    s.to_uppercase()
                } else if w.chars().next().is_some_and(up) {
                    let title = w.chars().skip(1).all(|c| !up(c));
                    // McRae: another word than Mcrae
                    format!("X{}{}", &s[1..], if title { "" } else { "q" })
                } else if w.chars().any(up) {
                    format!("{s}q")
                } else {
                    s
                }
            };
            if self.back.get(&t).is_none_or(|b| b == w) && t != w {
                break t;
            }
            salt += 1;
        };
        self.k.to.insert(w.to_string(), t.clone());
        self.back.insert(t.clone(), w.to_string());
        self.changed = true;
        t
    }
    pub fn text(&mut self, s: &str) -> String {
        if !self.on {
            return s.to_string();
        }
        let mut out = String::with_capacity(s.len());
        for (k, r) in runs(s) {
            let low = r.to_lowercase();
            let hide = match k {
                Run::Tax => true,
                Run::Digits => r.len() >= 10 || r.len() >= 6 && self.k.secret.contains(&low),
                Run::Letters => {
                    r.chars().count() >= 3
                        && !PLAIN.contains(&low.as_str())
                        && !self.back.contains_key(r)
                        && (self.k.secret.contains(&low) || !self.k.shown.contains(&low))
                }
                Run::Other => false,
            };
            if hide {
                out.push_str(&self.token(k, r));
            } else {
                out.push_str(r);
            }
        }
        out
    }
    /// As it may be shown. `amount`: the column holds amounts, which `--scale` changes.
    pub fn value(&mut self, v: &Value, amount: bool) -> String {
        match (v, self.factor) {
            (Value::Num(_) | Value::Int(_), Some(f)) if amount => show(&Value::Num(
                (v.as_f64().unwrap_or(0.0) * f * 1e4).round() / 1e4,
            )),
            (Value::Text(t), _) => self.text(t.trim_end()),
            (Value::DateTime(t), _) if t.time() != chrono::NaiveTime::MIN => {
                t.format("%Y-%m-%d %H:%M:%S").to_string()
            }
            (Value::Int(_), _) if self.on => self.text(&show(v)),
            _ => show(v),
        }
    }
    /// Made-up words turned back into the real ones.
    pub fn undo(&self, s: &str) -> String {
        if !self.on {
            return s.to_string();
        }
        let whole = |r: &str| self.back.get(r).cloned();
        runs(s)
            .into_iter()
            .map(|(_, r)| whole(r).unwrap_or_else(|| r.to_string()))
            .collect()
    }
    /// The same inside the texts of a statement only: table names stay as they are.
    pub fn undo_sql(&self, sql: &str) -> String {
        if !self.on {
            return sql.to_string();
        }
        let mut out = String::new();
        for (i, p) in sql.split('\'').enumerate() {
            if i > 0 {
                out.push('\'');
            }
            if i % 2 == 1 {
                out.push_str(&self.undo(p).replace('\'', "''"));
            } else {
                out.push_str(p);
            }
        }
        out
    }
    /// A SELECT as it may be shown: its texts are masked, its names are not.
    pub fn sql(&mut self, sql: &str) -> String {
        self.quoted(sql, '\'')
    }
    /// The same for a definition file, whose headings and words stay.
    pub fn text_in_quotes(&mut self, s: &str) -> String {
        if !self.on {
            return s.to_string();
        }
        s.lines()
            .map(|l| match l.split_once("value = ") {
                Some((a, b)) => format!("{a}value = {}\n", self.quoted(b, '"')),
                None => format!("{l}\n"),
            })
            .collect()
    }
    fn quoted(&mut self, s: &str, q: char) -> String {
        if !self.on {
            return s.to_string();
        }
        let p: Vec<String> = s
            .split(q)
            .enumerate()
            .map(|(i, p)| {
                if i % 2 == 1 {
                    self.text(p)
                } else {
                    p.to_string()
                }
            })
            .collect();
        p.join(&q.to_string())
    }
    /// A message of the database may quote a value: what stands in quotes is masked unless `known` has it.
    pub fn message(&mut self, s: &str, known: &str) -> String {
        if !self.on {
            return s.to_string();
        }
        let mut out = String::new();
        for (k, r) in runs(s) {
            let low = r.to_lowercase();
            let hide = matches!(k, Run::Letters | Run::Digits | Run::Tax)
                && self.k.secret.contains(&low)
                && !known.contains(r)
                || k == Run::Digits && r.len() >= 10;
            if hide {
                out.push_str(&self.token(k, r));
            } else {
                out.push_str(r);
            }
        }
        out
    }
}
/// A column of the database or of an answer: decimal by its type, or by what is in it.
pub fn amount_column(c: &model::Column) -> bool {
    c.kind == Kind::Num || amounts(&c.cells)
}
/// Amounts are the number columns with decimals; one slipped point does not make them so.
pub fn amounts<'a>(cells: impl IntoIterator<Item = &'a Value>) -> bool {
    let (mut all, mut with) = (0, 0);
    for v in cells {
        match v {
            Value::Num(x) if x.fract() != 0.0 => (all, with) = (all + 1, with + 1),
            Value::Num(_) | Value::Int(_) => all += 1,
            _ => {}
        }
    }
    with * 50 > all
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mask() -> Mask {
        let p = Private {
            mask: true,
            scale: true,
            secret: crate::work::random(),
            ..Default::default()
        };
        Mask::load(&p, None)
    }
    fn words(n: usize) -> Vec<String> {
        // made while it runs
        (0..n)
            .map(|i| {
                format!(
                    "W{}",
                    "abcdefgh"
                        .chars()
                        .cycle()
                        .skip(i)
                        .step_by(i % 5 + 1)
                        .take(5)
                        .collect::<String>()
                )
            })
            .collect()
    }
    #[test]
    fn stable_and_back() {
        let mut m = mask();
        for w in words(40) {
            let s = format!("DR. {} {}, 12/4", w, w.to_uppercase());
            let t = m.text(&s);
            assert!(t.starts_with("DR. X") && t.ends_with(", 12/4"), "{t}");
            assert!(!t.contains(&w));
            assert_eq!(t, m.text(&s));
            assert_eq!(m.undo(&t), s);
            // shown text that is shown again stays what it is
            assert_eq!(m.text(&t), t);
        }
    }
    #[test]
    fn case_goes_along() {
        let mut m = mask();
        let w = words(3).pop().unwrap();
        assert_eq!(m.text(&w).to_uppercase(), m.text(&w.to_uppercase()));
        assert_eq!(m.text(&w).to_lowercase(), m.text(&w.to_lowercase()));
    }
    #[test]
    fn long_digits_and_tax_numbers() {
        let mut m = mask();
        let phone = (0..10)
            .map(|i| char::from(b'1' + (i * 7 % 9) as u8))
            .collect::<String>();
        let t = m.text(&phone);
        assert!(t != phone && t.len() == 10);
        assert_eq!(m.undo(&t), phone);
        let tax = format!("27{}1234{}1Z5", "QWERT", "F");
        let t = m.text(&tax);
        assert!(
            t.starts_with('X') && !t.contains("QWERT") && !t.contains("1234"),
            "{t}"
        );
        assert_eq!(m.undo(&t), tax);
    }
    #[test]
    fn sql_texts_only() {
        let mut m = mask();
        let w = words(5).pop().unwrap();
        let t = m.text(&w);
        let sql = format!("SELECT \"{t}\" FROM {t} WHERE a = '{t} & {t}'");
        assert_eq!(
            m.undo_sql(&sql),
            format!("SELECT \"{t}\" FROM {t} WHERE a = '{w} & {w}'")
        );
    }
    #[test]
    fn names_of_columns() {
        for n in [
            "CustNm",
            "cust_nm",
            "strCustName",
            "PT_NAME",
            "PARTYNAME",
            "MobileNo",
        ] {
            assert!(hinted(n, HINTS), "{n}");
        }
        for n in ["qty", "INV_DT", "itm_cd", "strWard"] {
            assert!(!hinted(n, HINTS), "{n}");
        }
    }
}
