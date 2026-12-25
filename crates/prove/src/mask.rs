//! Personal text replaced by made-up words before anything is shown.
//!
//! It works word by word: every word of a personal column gets one made-up word for good, so
//! `Mr. Ravi Rao` and `RAVI RAO` still look alike, tables still join and pieces of text can still be
//! followed. Whatever text turns up that is in no harmless column is masked as well (a remark in a
//! workbook, half a name cut out by a SELECT). What the analyst writes with made-up words is turned
//! back before it reaches the database.
use crate::plain::{report, Count, In};
use crate::probe::{look, Probe};
use crate::work::Private;
use find::cell::show;
use model::{Database, Finding, Kind, Layout, Region, Value};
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
    "month", "date", "old", "new", "free", "sheet", "to", "of", "on", "by", "in", "at", "no", "co", "dr", "st", "rd", "am", "pm",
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

/// Free text about anything: its words are ordinary ones, so they do not hide a word of a heading or a file name.
#[rustfmt::skip]
const FREE: &[&str] = &[
    "remark", "remarks", "rem", "rems", "rmk", "rmks", "narr", "narration", "note", "notes", "comment", "comments", "cmt", "diag",
    "diagnosis", "txt", "text", "msg", "message", "memo", "descr", "description", "detail", "details", "particulars", "reason",
    "instr", "instruction", "instructions", "addr", "address", "street",
];
/// About a person or a firm, whatever else the name of the column says.
#[rustfmt::skip]
const WHO: &[&str] = &[
    "party", "customer", "cust", "client", "buyer", "supplier", "supp", "vendor", "patient", "driver", "doctor", "broker", "agent",
    "salesman", "person", "emp", "employee", "staff", "worker", "operator", "user", "contact", "attn", "father", "husband", "owner",
    "member", "farmer", "tenant", "student", "guest", "donor", "partner", "firm", "consignee", "debtor", "creditor", "collector",
    "teacher", "inspector", "merchant", "dealer", "cliente", "proveedor", "empleado", "paciente", "fornecedor", "kunde", "kunden",
    "lieferant", "mitarbeiter", "klient", "kontrahent", "pracownik",
];
/// `item_name`, or `name` in the table `item`: about a thing.
#[rustfmt::skip]
const THING: &[&str] = &[
    "item", "itm", "product", "prod", "article", "goods", "material", "mat", "metal", "stone", "design", "category", "cat", "group",
    "grp", "type", "types", "groups", "items", "charge", "charges", "code", "codes", "stock", "godown", "warehouse", "voucher", "feed", "tax", "stage", "process", "status", "stat", "dept", "department", "machine", "service", "size", "shade", "colour",
    "color", "unit", "uom", "grade", "loc", "location", "sku", "brand", "model", "test", "menu",
];
const TOWN: &[&str] = &[
    "city", "town", "state", "district", "region", "country", "place",
];
/// What databases say about a statement. These words stay in a message, whoever is called so.
#[rustfmt::skip]
const SAID: &[&str] = &[
    "near", "syntax", "error", "such", "column", "columns", "table", "function", "ambiguous", "name", "type", "types", "value",
    "values", "varchar", "nvarchar", "char", "character", "varying", "text", "int", "integer", "bigint", "smallint", "numeric",
    "decimal", "double", "real", "float", "precision", "datetime", "time", "timestamp", "bit", "boolean", "converting",
    "conversion", "convert", "failed", "when", "data", "invalid", "input", "from", "operator", "does", "exist", "group",
    "order", "having", "aggregate", "must", "appear", "clause", "used", "using", "misuse", "wrong", "number", "arguments",
    "argument", "unknown", "field", "list", "incorrect", "truncated", "format", "range", "out", "division", "divide", "zero",
    "arithmetic", "overflow", "subquery", "returned", "returns", "more", "than", "one", "row", "rows", "expression",
    "expected", "unrecognized", "token", "incomplete", "malformed", "json", "string", "literal", "relation", "schema",
    "database", "answered", "refused", "only", "reading", "allowed", "word", "put", "quotes", "system", "statement",
    "select", "with", "where", "join", "union", "case", "then", "else", "end", "like", "between", "distinct", "limit",
    "offset", "left", "right", "inner", "outer", "cross", "null", "is", "or", "as", "it", "be", "an", "was", "were", "has",
    "are", "this", "that", "took", "too", "long", "limit", "reached", "found", "into", "cannot", "could", "context",
    "contained", "either", "multi", "part", "identifier", "bound", "object", "parameter", "parameters", "supplied", "single",
    "lines", "workbook", "copied", "exceptions", "rule",
];

#[derive(Default, Serialize, Deserialize)]
struct Kept {
    /// word as it stands in the data -> made-up word
    to: HashMap<String, String>,
    /// words (small letters) of harmless columns
    shown: HashSet<String>,
    /// words (small letters) and long digits of personal columns
    secret: HashSet<String>,
    /// those of `secret` that name somebody or something: hidden in headings, sheet and file names too
    #[serde(default)]
    names: HashSet<String>,
    /// names of personal columns, and of those with long numbers (small letters)
    #[serde(default)]
    columns: HashSet<String>,
    #[serde(default)]
    numbers: HashSet<String>,
    /// words of table and column names, which the analyst sees anyway
    #[serde(default)]
    schema: HashSet<String>,
    /// words that name nobody though somebody may be called so: shown everywhere
    #[serde(default)]
    common: HashSet<String>,
    /// words of the trade: shown in headings and in the names of sheets and files
    #[serde(default)]
    trade: HashSet<String>,
    /// words that may be ordinary: shown in headings, hidden in the names of sheets and files
    #[serde(default)]
    maybe: HashSet<String>,
}
/// Did this program open a masked folder? For the last words of a crash.
static SEEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn seen() -> bool {
    SEEN.load(std::sync::atomic::Ordering::Relaxed)
}
#[derive(Default)]
pub struct Mask {
    pub on: bool,
    /// Amounts are multiplied by this before they are shown.
    pub factor: Option<f64>,
    key: u64,
    k: Kept,
    back: HashMap<String, String>,
    /// the real words of `back`, small letters
    real: HashSet<String>,
    changed: bool,
    /// The answer may hold pieces of masked words, or of long numbers.
    pieces: bool,
    digits: bool,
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
/// `remark2` is one of `remark`.
fn said(name: &str, by: &[&str]) -> bool {
    parts(name).iter().any(|p| {
        let p = p.trim_end_matches(|c: char| c.is_ascii_digit());
        let one = p.strip_suffix('s').unwrap_or(p);
        by.contains(&p) || by.contains(&one) || by.iter().any(|b| b.len() > 3 && p.ends_with(b))
    })
}
/// What the texts of a personal column are about.
fn about(table: &str, column: &str, texts: &HashSet<String>) -> In {
    let words = |s: &String| runs(s).iter().filter(|r| r.0 == Run::Letters).count();
    if said(column, WHO) {
        return In::Name(true);
    }
    if said(column, TOWN) {
        return In::Town(0);
    }
    let long = texts.iter().filter(|s| words(s) >= 6).count();
    if said(column, FREE) || long * 3 > texts.len() {
        return In::Free;
    }
    let only = || hinted(column, &["name", "nm", "title"]);
    if said(table, WHO) {
        return In::Name(true);
    }
    match said(column, THING) || only() && said(table, THING) {
        true => In::Thing(true),
        // chosen by its name, or only by how many words it holds?
        false => In::Name(hinted(column, HINTS)),
    }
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

/// A sample of a column that holds nothing but one or two letters: initials of people, perhaps.
fn initials(seen: &HashSet<String>) -> Option<String> {
    let short = |s: &&String| {
        let t = s.trim();
        (1..=2).contains(&t.chars().count()) && t.chars().all(char::is_alphabetic)
    };
    let mut v: Vec<&str> = seen.iter().filter(short).map(|s| s.trim()).collect();
    if v.is_empty() || v.len() < seen.len() {
        return None;
    }
    v.sort_unstable();
    v.dedup();
    // yes or no
    if v.iter()
        .all(|s| ["y", "n", "t", "f"].contains(&s.to_lowercase().as_str()))
    {
        return None;
    }
    let more = if v.len() > 6 { ", ..." } else { "" };
    v.truncate(6);
    Some(v.join(", ") + more)
}

impl Mask {
    pub fn off() -> Mask {
        Mask::default()
    }
    pub fn load(p: &Private, kept: Option<Vec<u8>>) -> Mask {
        let k: Kept = kept
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if p.mask {
            SEEN.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        Mask {
            pieces: false,
            digits: false,
            real: k.to.keys().map(|w| w.to_lowercase()).collect(),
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
    /// Starts afresh each time: only the made-up words stay what they were.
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
        self.k = Kept {
            to: std::mem::take(&mut self.k.to),
            ..Default::default()
        };
        let mut count = Count::default();
        for t in &db.tables {
            for n in std::iter::once(&t.name).chain(t.columns.iter().map(|c| &c.name)) {
                self.k.schema.extend(parts(n));
                self.k.schema.insert(n.to_lowercase());
            }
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
                if !personal && wordy == 0 {
                    if let Some(s) = initials(&seen) {
                        open.push(format!("{}.{} ({s})", t.name, c.name));
                    }
                }
                if personal {
                    self.k.columns.insert(c.name.to_lowercase());
                }
                if long_numbers {
                    self.k.numbers.insert(c.name.to_lowercase());
                }
                let what = match personal {
                    true => about(&t.name, &c.name, &seen),
                    false => In::Thing(false),
                };
                let who = personal && matches!(what, In::Name(_) | In::Town(_));
                for s in &seen {
                    let r = runs(s);
                    let words: Vec<&str> = (r.iter())
                        .filter(|r| r.0 == Run::Letters)
                        .map(|r| r.1)
                        .collect();
                    count.text(what, &words);
                }
                if let In::Town(_) = what {
                    for v in c.cells.iter().filter(|v| !v.is_blank()) {
                        let s = show(v);
                        let r = runs(&s);
                        let words: Vec<&str> = (r.iter())
                            .filter(|r| r.0 == Run::Letters)
                            .map(|r| r.1)
                            .collect();
                        count.text(In::Town(1), &words);
                    }
                }
                for s in &seen {
                    for (k, r) in runs(s) {
                        let w = r.to_lowercase();
                        match k {
                            Run::Letters if personal => {
                                if who {
                                    self.k.names.insert(w.clone());
                                }
                                self.k.secret.insert(w)
                            }
                            Run::Letters => self.k.shown.insert(w),
                            Run::Digits if long_numbers && r.len() >= 6 => self.k.secret.insert(w),
                            _ => false,
                        };
                    }
                }
            }
        }
        [self.k.common, self.k.trade, self.k.maybe] = count.ordinary();
        self.changed = true;
        open
    }
    /// A word nobody is recognised by, in small letters. One of the list only where a harmless column has it.
    fn plain(&self, low: &str) -> bool {
        PLAIN.contains(&low)
            || self.k.common.contains(low)
            || low.len() > 2 && report(low) && self.k.shown.contains(low)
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
        self.real.insert(low);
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
                Run::Letters => self.hidden(r, &low),
                Run::Other => false,
            };
            let short = r.chars().count() < if k == Run::Digits { 6 } else { 3 };
            let piece = match k {
                Run::Letters => {
                    self.pieces && !self.back.contains_key(r) && !self.k.secret.contains(&low)
                }
                Run::Digits => self.digits && !hide,
                _ => false,
            };
            if piece && short {
                out.push('?');
            } else if hide || piece {
                out.push_str(&self.token(k, r));
            } else {
                out.push_str(r);
            }
        }
        out
    }
    /// A word of letters that must not be shown.
    fn hidden(&self, r: &str, low: &str) -> bool {
        if self.plain(low) || self.back.contains_key(r) {
            return false;
        }
        match r.chars().count() {
            0 | 1 => false,
            2 => self.k.secret.contains(low) && !self.k.shown.contains(low),
            _ => self.k.secret.contains(low) || !self.k.shown.contains(low),
        }
    }
    /// Does it hold letters that nobody was shown: no made-up word, no word of a harmless column?
    /// The answer must be the same whether somebody is called so or not. `parts`: single letters count too.
    pub fn strange(&self, s: &str, parts: bool) -> bool {
        self.on
            && runs(s).iter().any(|(k, r)| {
                let low = r.to_lowercase();
                let n = r.chars().count();
                *k == Run::Letters
                    && !self.back.contains_key(*r)
                    && !self.plain(&low)
                    && (n >= 3 || parts)
                    && (n < 3 || self.k.secret.contains(&low) || !self.k.shown.contains(&low))
            })
    }
    /// Looks at a statement as the analyst wrote it: may it be asked? Pieces of masked words are blotted out
    /// from here on. `ask`: rows are shown, so letters somebody guessed are refused too.
    pub fn allow(&mut self, sql: &str, ask: bool) -> Result<(), String> {
        (self.pieces, self.digits) = (false, false);
        if !self.on {
            return Ok(());
        }
        let p: Probe = look(sql, &self.k.columns, &self.k.numbers, &|s| {
            self.strange(s, true)
        });
        (self.pieces, self.digits) = (p.cuts, p.digits);
        if let Some(f) = p.codes {
            return Err(format!("refused: {f}() would spell out a masked column. Join, group and count by the whole value"));
        }
        if let Some(t) = p.guess.filter(|_| ask) {
            return Err(format!("refused: '{t}' is compared with a masked column, but it is no word this folder shows. Compare masked columns only with whole made-up words, as the tools write them"));
        }
        Ok(())
    }
    pub fn cut(&self) -> bool {
        self.pieces || self.digits
    }
    /// A heading, the name of a file or of a sheet: only words that name somebody are hidden.
    /// `sure`: a word that may be ordinary is shown, for the headings are what a report is understood by.
    fn label(&mut self, s: &str, sure: bool) -> String {
        if !self.on {
            return s.to_string();
        }
        let mut out = String::new();
        for (k, w) in runs(s) {
            let low = w.to_lowercase();
            let hide = match k {
                Run::Letters => self.names(w, &low, sure),
                Run::Digits => w.len() >= 6 && self.k.secret.contains(&low),
                Run::Tax => true,
                Run::Other => false,
            };
            match hide {
                true => out.push_str(&self.token(k, w)),
                false => out.push_str(w),
            }
        }
        out
    }
    fn names(&self, r: &str, low: &str, sure: bool) -> bool {
        let one = low.strip_suffix('s').unwrap_or(low);
        let many = format!("{low}s");
        let is = |set: &HashSet<String>| [low, one, &many].iter().any(|w| set.contains(*w));
        self.k.names.contains(low)
            && r.chars().count() > 1
            && !self.back.contains_key(r)
            && !self.plain(low)
            && !report(low)
            && !HINTS.contains(&low)
            && !is(&self.k.schema)
            && !is(&self.k.trade)
            && !(sure && is(&self.k.maybe))
    }
    pub fn heading(&mut self, s: &str) -> String {
        self.label(s, true)
    }
    pub fn place(&mut self, s: &str) -> String {
        self.label(s, false)
    }
    /// A list of the workbooks with the names in its headings, sheets and files hidden. The cells stay: they
    /// are compared, and masked when shown.
    pub fn region(&mut self, r: &Region) -> Region {
        let mut o = r.clone();
        if !self.on {
            return o;
        }
        o.id = self.place(&r.id);
        o.workbook = self.place(&r.workbook);
        for f in &mut o.fields {
            f.heading = self.heading(&f.heading);
            f.also = f.also.iter().map(|h| self.heading(h)).collect();
            if let Some((t, _)) = &mut f.formula {
                let sheet = self.place(t);
                *t = self.quoted(&sheet, '"');
            }
        }
        if let Layout::Cross { measures } = &mut o.layout {
            *measures = measures.iter().map(|h| self.heading(h)).collect();
        }
        let mut known: HashMap<String, String> = HashMap::new();
        for c in o.rows.iter_mut().flat_map(|r| &mut r.cells) {
            if let Some((sheet, cell)) = c.at.rsplit_once('!') {
                let s = known
                    .entry(sheet.to_string())
                    .or_insert_with(|| self.place(sheet));
                c.at = format!("{s}!{cell}");
            }
        }
        o
    }
    /// What `prove` found, for the app: with the real names again.
    pub fn undo_finding(&self, f: Finding) -> Finding {
        if !self.on {
            return f;
        }
        fn walk(m: &Mask, v: &mut serde_json::Value) {
            match v {
                serde_json::Value::String(s) => *s = m.undo(s),
                serde_json::Value::Array(a) => a.iter_mut().for_each(|v| walk(m, v)),
                serde_json::Value::Object(o) => o.values_mut().for_each(|v| walk(m, v)),
                _ => {}
            }
        }
        // the statement goes to the database as it was proven; only the headings it fills are turned back
        let sql = f.sql.clone().map(|mut q| {
            q.key = q.key.iter().map(|k| self.undo(k)).collect();
            q.columns = q
                .columns
                .iter()
                .map(|c| (self.undo(&c.0), c.1.clone()))
                .collect();
            q
        });
        let Ok(mut v) = serde_json::to_value(&f) else {
            return f;
        };
        walk(self, &mut v);
        match serde_json::from_value::<Finding>(v) {
            Ok(mut o) => {
                o.sql = sql;
                o
            }
            Err(_) => f,
        }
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
            (Value::Num(x), _) if self.on && x.fract() == 0.0 => self.text(&show(v)),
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
    /// A definition or its SELECT written when other words of the headings were masked: each heading as it
    /// is shown now. `real`: the headings of the list, as they stand in the workbook.
    pub fn renamed(&mut self, s: &str, real: &[String], sql: bool) -> String {
        if !self.on {
            return s.to_string();
        }
        let now: HashMap<&str, String> = (real.iter())
            .map(|h| (h.as_str(), self.heading(h)))
            .collect();
        let quoted = |m: &Mask, p: &str| now.get(m.undo(p).as_str()).cloned();
        // a name without quotes is one made-up word
        let bare = |m: &Mask, p: &str| -> String {
            let mut out = String::new();
            let word = |c: char| c.is_alphanumeric() || c == '_';
            let mut rest = p;
            while let Some(a) = rest.find(word) {
                let z = rest[a..].find(|c| !word(c)).map_or(rest.len(), |z| a + z);
                let w = &rest[a..z];
                out += &rest[..a];
                match m.back.get(w).and_then(|r| now.get(r.as_str())) {
                    Some(n) => out += n,
                    None => out += w,
                }
                rest = &rest[z..];
            }
            out + rest
        };
        let line = |m: &Mask, s: &str| -> String {
            let mut out = String::new();
            for (i, p) in s.split('"').enumerate() {
                if i > 0 {
                    out.push('"');
                }
                match i % 2 {
                    1 => out += &quoted(m, p).unwrap_or_else(|| p.to_string()),
                    _ => out += &bare(m, p),
                }
            }
            out
        };
        if sql {
            return texts(s)
                .into_iter()
                .map(|(text, p)| match text {
                    true => p.to_string(),
                    false => line(self, p),
                })
                .collect();
        }
        s.lines()
            .map(|l| match l.split_once("value = ") {
                Some((a, b)) => format!("{}value = {b}\n", line(self, a)),
                None => line(self, l) + "\n",
            })
            .collect()
    }
    /// The same inside the texts of a statement only: names of tables and columns stay as they are.
    pub fn undo_sql(&self, sql: &str) -> String {
        if !self.on {
            return sql.to_string();
        }
        texts(sql)
            .into_iter()
            .map(|(text, p)| match text {
                true => self.undo(p),
                false => p.to_string(),
            })
            .collect()
    }
    /// A SELECT as it may be shown: its texts are masked, its names are not.
    pub fn sql(&mut self, sql: &str) -> String {
        if !self.on {
            return sql.to_string();
        }
        texts(sql)
            .into_iter()
            .map(|(text, p)| match text {
                true => self.text(p),
                false => p.to_string(),
            })
            .collect()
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
    /// A message of our own: only what it quotes can be somebody's.
    pub fn alarm(&mut self, s: &str, shown: &str) -> String {
        match (s.find('"'), s.rfind('"')) {
            (Some(a), Some(z)) if self.on && a < z => {
                let said = self.message(&s[a..=z], shown);
                format!("{}{said}{}", &s[..a], &s[z + 1..])
            }
            _ => s.to_string(),
        }
    }
    /// A message of the database about the statement `shown`: it may name a value. Every word
    /// known to be somebody's is hidden, and between the first and the last quotation mark every word that
    /// neither the statement nor a harmless column has.
    pub fn message(&mut self, s: &str, shown: &str) -> String {
        if !self.on {
            return s.to_string();
        }
        let known: HashSet<&str> = runs(shown).into_iter().map(|r| r.1).collect();
        let quote = |c: char| {
            matches!(
                c,
                '\'' | '"' | '`' | '\u{201c}' | '\u{201d}' | '\u{ab}' | '\u{bb}'
            )
        };
        let (a, z) = (s.find(quote), s.rfind(quote));
        let mut out = String::new();
        let mut at = 0;
        for (k, r) in runs(s) {
            let low = r.to_lowercase();
            let within = a.is_some_and(|a| at > a) && z.is_some_and(|z| at < z);
            at += r.len();
            let stays = known.contains(r) || self.back.contains_key(r);
            let theirs = self.k.secret.contains(&low) || self.real.contains(&low);
            let said = SAID.contains(&low.as_str()) || self.plain(&low);
            let n = r.chars().count();
            let hide = !stays
                && match k {
                    Run::Letters if within => {
                        !said
                            && !self.k.schema.contains(&low)
                            && (theirs || !self.k.shown.contains(&low))
                    }
                    Run::Letters => theirs && !said && n > 1,
                    Run::Digits => n >= 10 || n >= 6 && (theirs || within),
                    Run::Tax => true,
                    Run::Other => false,
                };
            match hide {
                true if n < 3 => out.push('?'),
                true => out.push_str(&self.token(k, r)),
                false => out.push_str(r),
            }
        }
        out
    }
}
/// A statement in pieces; true: the inside of a text in single quotes. What stands in the quotes of a name is
/// no text, whatever is in it.
fn texts(sql: &str) -> Vec<(bool, &str)> {
    let mut out = vec![];
    let (mut from, mut end): (usize, Option<char>) = (0, None);
    for (i, c) in sql.char_indices() {
        match end {
            Some(e) if c == e => {
                if c == '\'' {
                    out.push((true, &sql[from..i]));
                    from = i;
                }
                end = None;
            }
            Some(_) => {}
            None => {
                end = match c {
                    '\'' => Some('\''),
                    '"' => Some('"'),
                    '`' => Some('`'),
                    '[' => Some(']'),
                    _ => None,
                };
                if c == '\'' {
                    out.push((false, &sql[from..i + 1]));
                    from = i + 1;
                }
            }
        }
    }
    out.push((end == Some('\''), &sql[from..]));
    out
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
