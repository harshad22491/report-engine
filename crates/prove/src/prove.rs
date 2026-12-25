//! Runs a definition for the dates of the old workbooks and compares cell by cell.
//! Of the dates kept aside it says only how much is right.
use crate::accept;
use crate::alarm;
use crate::ask::{column_name, log, mask_of, problem, save_mask, short};
use crate::cover::{Count, Cover};
use crate::def::{load, same_name, Def, Verdict};
use crate::filed;
use crate::habits::{habit, on, At};
use crate::hint;
use crate::join::{apart, SHEET};
use crate::look::{look, zeros, Look, Seen};
use crate::mask::{amounts, Mask};
use crate::span::span_of;
use crate::ties::{cut_off, lines_tied, seconds, sides, tie, Items};
use crate::values::Values;
use crate::whose;
use crate::words::{self, Words};
use crate::work::{aside, Report, Work};
use crate::{text, Args, Res};
use chrono::{Datelike, Days, Months, NaiveDate};
use find::cell::{agree, clean, decimals, key, number, round, show, text_date, Key, BLANK};
use find::reg::{Fld, Is, Reg};
use model::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Right and all.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tally {
    pub right: usize,
    pub all: usize,
}
impl Tally {
    fn add(&mut self, ok: bool) {
        self.all += 1;
        self.right += ok as usize;
    }
    pub fn rate(&self) -> f64 {
        if self.all == 0 {
            0.0
        } else {
            self.right as f64 / self.all as f64
        }
    }
    /// Whole percent, never 100 unless all is right.
    fn percent(&self) -> String {
        if self.all == 0 {
            return "-".into();
        }
        let p = (self.rate() * 100.0).round() as usize;
        format!("{}%", if self.right < self.all { p.min(99) } else { p })
    }
    /// At least `share` right; one slip is allowed among eight or more.
    fn holds(&self, share: f64) -> bool {
        self.rate() >= share || self.all >= 8 && self.all - self.right <= 1
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Say {
    Accepted,
    /// Nothing is left to find out from the workbook, but somebody must answer first. The app does not fill
    /// the column before that.
    Waits,
    #[default]
    NotSure,
}
#[derive(Clone, Debug)]
pub struct ColumnResult {
    pub heading: String,
    pub verdict: Option<Verdict>,
    pub open: Tally,
    pub kept: Tally,
    /// Agreement beyond what shuffled lines would give: 1 = all of it, 0 = chance.
    pub beyond: f64,
    pub say: Say,
    pub why: String,
    /// Other words for the same values on the latest dates.
    pub words: Option<Words>,
    /// Misses on the kept dates that are slips of the hand, each by itself.
    pub explained: usize,
    /// Right but for a few codes, where the workbook goes another way: what to ask.
    pub doubt: Option<String>,
}
#[derive(Clone, Debug, Default)]
pub struct RowsResult {
    pub open: Tally,
    pub open_extra: usize,
    pub kept: Tally,
    pub kept_extra: usize,
    /// Rows for dates the workbook does not cover: a gap, or a last day that is only partly filled.
    pub not_covered: usize,
    pub ok: bool,
    pub why: String,
    /// Accepted but for a few codes: what to ask.
    pub doubt: Option<String>,
}
/// A question that is left on a part of the lines: the app marks them until an administrator has answered.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Doubt {
    /// The column in question; None: which lines there are.
    pub heading: Option<String>,
    /// The lines that have one of `values` under this heading, from the day `from` on.
    pub by: String,
    pub values: Vec<Value>,
    pub from: Option<NaiveDate>,
    pub text: String,
}
/// What `prove` keeps for the app about one list: the finding, and what goes beyond it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Proven {
    #[serde(flatten)]
    pub finding: Finding,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub doubts: Vec<Doubt>,
    /// The rows are not accepted, but the columns fit the lines that were found. This is the finding as it
    /// holds once a person has said that the rows are right.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<Box<Finding>>,
}
/// A line of the workbook and a row of the SELECT that say the same thing.
type Pair = (usize, usize);

pub struct Proof {
    pub rows: RowsResult,
    pub columns: Vec<ColumnResult>,
    pub finding: Finding,
    pub doubts: Vec<Doubt>,
    pub waiting: Option<Finding>,
    /// Every difference on open dates, one per line, for `diff/NAME.tsv`.
    pub differences: String,
    /// For the analyst; masked, and never about the dates kept aside.
    pub text: String,
    pub done: bool,
    /// How the SELECT names each sheet, where the report is a list per sheet.
    pub sheets: BTreeMap<String, String>,
}

pub fn prove(a: &[String]) -> Res<()> {
    let a = Args::new(a, &[])?;
    a.only(&["work", "out", "examples"])?;
    let w = Work::find(a.get("work"))?;
    let examples: Option<usize> = match a.get("examples") {
        None => None,
        Some("all") => Some(usize::MAX),
        Some(n) => Some(n.parse().map_err(|_| "--examples needs a number, or all")?),
    };
    if let Some(out) = a.get("out").filter(|_| w.p.mask) {
        let dir = |p: &std::path::Path| {
            std::path::absolute(p)
                .ok()
                .and_then(|p| Some(p.parent()?.canonicalize().unwrap_or(p.parent()?.into())))
        };
        let here = w.dir.canonicalize().map_err(text)?;
        if dir(std::path::Path::new(out)).is_none_or(|d| d.starts_with(&here)) {
            return Err("this folder is masked, and that file holds the real names: name a place outside the work folder".into());
        }
    }
    let which: Vec<Report> = if a.words.is_empty() {
        w.p.reports.clone()
    } else {
        a.words
            .iter()
            .map(|n| w.report(n).cloned())
            .collect::<Res<_>>()?
    };
    let mut m = mask_of(&w);
    let regions = w.regions()?;
    let mut s = source::open(&w.p.db).map_err(|e| problem(&e, &mut m, "", ""))?;
    let mut tries: BTreeMap<String, Vec<u64>> = w.kept("tries.json").unwrap_or_default();
    let mut findings: BTreeMap<String, Proven> = w.kept("proved.json").unwrap_or_default();
    let mut short_list = vec![];
    let mut open = 0;
    let brief = which.len() > 1;
    for r in &which {
        let parts = r.parts(&regions)?;
        let raw = &m.region(&r.whole(&regions)?);
        let told = r.told(&mut m);
        if across(raw) {
            println!("== {}: {ACROSS}\n", r.name);
            short_list.push(format!("{}: {ACROSS}", r.name));
            continue;
        }
        // only what is proved now counts
        parts.iter().for_each(|p| {
            findings.remove(&p.id);
        });
        let d = match load(&w, &r.name, &m) {
            Ok(d) => d,
            Err(e) => {
                println!("{}: {e}\n", r.name);
                open += 1;
                short_list.push(format!("{}: no definition  <-- open", r.name));
                continue;
            }
        };
        if let Some(why) = &d.skip {
            println!("== {}: left out: {why}\n", r.name);
            short_list.push(format!("{}: left out", r.name));
            continue;
        }
        log(&w, "prove", &format!("{} {}", r.name, d.shown));
        let seen = tries.entry(r.name.clone()).or_default();
        let h = seal(&format!("{}{}", d.source, d.shown));
        if !seen.contains(&h) {
            seen.push(h);
        }
        let n = seen.len();
        match check(
            s.as_mut(),
            raw,
            &told,
            &d,
            &mut m,
            examples.unwrap_or(if brief { 0 } else { 3 }),
            &|| Values::load(&std::fs::read(w.private.join("values.bin")).ok()?).ok(),
        ) {
            Ok(p) => {
                w.write(&format!("diff/{}.tsv", r.name), &p.differences)?;
                print!("{}", p.text);
                if n > 15 {
                    println!("CAUTION this is version {n}. The dates kept aside have been asked so often that they prove less; settle what is left as typed or ask the client.");
                }
                println!();
                let count =
                    |t: &dyn Fn(&ColumnResult) -> bool| p.columns.iter().filter(|c| t(c)).count();
                let sure = |c: &ColumnResult| c.say == Say::Accepted && c.doubt.is_none();
                let typed = |c: &ColumnResult| c.verdict == Some(Verdict::Typed);
                let selected = |c: &ColumnResult| c.verdict.as_ref().is_some_and(|v| v.selects());
                short_list.push(format!(
                    "{}: {} columns: {} from the database, {} formula or fixed, {} typed, {} waiting for an answer, {} NOT SURE; rows {}{}",
                    r.name,
                    p.columns.len(),
                    count(&|c| sure(c) && selected(c)),
                    count(&|c| sure(c) && !selected(c) && !typed(c)),
                    count(&typed),
                    count(&|c| c.say == Say::Waits || c.doubt.is_some()),
                    count(&|c| c.say == Say::NotSure),
                    match (p.rows.ok, p.rows.doubt.is_some(), p.waiting.is_some()) {
                        (true, false, _) => "accepted",
                        (true, true, _) => "accepted, a question left",
                        (_, _, true) => "NOT accepted, the columns wait for them",
                        _ => "NOT accepted",
                    },
                    if p.done { "" } else { "  <-- open" }
                ));
                open += !p.done as usize;
                let names: BTreeMap<String, String> = p
                    .sheets
                    .iter()
                    .map(|(k, v)| (m.undo(k), v.clone()))
                    .collect();
                let split =
                    |f: Finding| apart(&m.undo_finding(f), &parts, r.sheets.then_some(&names));
                let whole = split(p.finding);
                let mut waiting = p.waiting.map(split).unwrap_or_default();
                let doubts: Vec<Doubt> = (p.doubts.iter())
                    .map(|q| Doubt {
                        heading: q.heading.as_ref().map(|h| m.undo(h)),
                        by: m.undo(&q.by),
                        text: m.undo(&q.text),
                        ..q.clone()
                    })
                    .collect();
                for (k, mut f) in whole.into_iter().enumerate() {
                    let mut later = waiting.get_mut(k).map(std::mem::take);
                    // the statement of one sheet is another one: it must run too
                    let own = f
                        .sql
                        .as_ref()
                        .or(later.as_ref().and_then(|w| w.sql.as_ref()));
                    if let Some(text) = own.filter(|_| r.sheets).map(|q| q.text.clone()) {
                        let day = r.cut.unwrap_or_default();
                        if let Err(e) = run(s.as_mut(), &text, day, day) {
                            println!(
                                "{}: its own rows cannot be taken out of the SELECT: {}",
                                m.place(&f.region),
                                problem(&e, &mut m, &d.shown, &text)
                            );
                            f.sql = None;
                            later = None;
                        }
                    }
                    let one = Proven {
                        doubts: doubts.clone(),
                        waiting: later.filter(|w| w.sql.is_some()).map(Box::new),
                        finding: f,
                    };
                    findings.insert(one.finding.region.clone(), one);
                }
            }
            Err(e) => {
                println!("{}: {e}\n", r.name);
                open += 1;
                short_list.push(format!("{}: could not be checked  <-- open", r.name));
            }
        }
    }
    w.keep("tries.json", &tries)?;
    w.keep("proved.json", &findings)?;
    save_mask(&w, &mut m)?;
    if brief {
        println!("SUMMARY\n  {}", short_list.join("\n  "));
        match open {
            0 => println!("All settled."),
            n => println!("NOT settled: {n} of {} reports are open.", which.len()),
        }
    }
    if let Some(out) = a.get("out") {
        let all: Vec<&Proven> =
            w.p.reports
                .iter()
                .flat_map(|r| std::iter::once(&r.region).chain(&r.more))
                .filter_map(|id| findings.get(id))
                .collect();
        std::fs::write(out, serde_json::to_vec_pretty(&all).map_err(text)?).map_err(text)?;
        println!(
            "{} lists written to {out}, for the app; {} of them with rows that are proven{}. It holds real values: not for an AI.",
            all.len(),
            all.iter().filter(|f| f.finding.sql.is_some()).count(),
            match all.iter().filter(|f| f.waiting.is_some()).count() {
                0 => String::new(),
                n => format!(", {n} that wait for a yes to their rows"),
            }
        );
    }
    Ok(())
}
pub const ACROSS: &str = "laid out across, a day per heading: not provable as a list";
/// A sheet whose headings are days, that the reader took for a list.
pub fn across(raw: &Region) -> bool {
    let own: Vec<&str> = (raw.fields.iter())
        .filter(|f| !f.derived)
        .map(|f| f.heading.as_str())
        .collect();
    let day = |h: &&&str| {
        let mut p = h.split(" / ");
        p.any(|p| text_date(p, false).or(text_date(p, true)).is_some())
    };
    let n = own.iter().filter(day).count();
    n >= 10 && n * 2 >= own.len()
}
/// With fewer lines kept aside the app asks an administrator first (`proof::ENOUGH_CELLS` there).
const SEEN_ENOUGH: usize = 20;
fn seal(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.split_whitespace().for_each(|w| w.hash(&mut h));
    h.finish()
}

/// The answer of a SELECT as rows of clean values.
struct Made {
    names: Vec<String>,
    rows: Vec<Vec<Value>>,
    seconds: f64,
    /// Columns where the SELECT itself writes ditto marks.
    marks: Vec<usize>,
}
/// Longest a SELECT may take; for a longer period than a month, longest per month.
pub const SECONDS: u32 = 60;
fn run(
    s: &mut dyn source::Source,
    sql: &str,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Made, source::Error> {
    *s.limits() = source::Limits {
        rows: 1_000_000,
        seconds: SECONDS,
        ..source::Limits::default()
    };
    let r = match s.select(sql, from, to) {
        Ok(r) => r,
        // too much for one go: month by month
        Err(source::Error::Timeout(t)) if (to - from).num_days() > 31 => {
            let mut all: Option<Made> = None;
            let began = std::time::Instant::now();
            let mut a = from;
            while a <= to {
                let next = a
                    .with_day(1)
                    .and_then(|d| d.checked_add_months(Months::new(1)));
                let Some(next) = next else {
                    return Err(source::Error::Timeout(t));
                };
                let z = (next - Days::new(1)).min(to);
                if began.elapsed().as_secs() > 90 {
                    return Err(source::Error::Timeout(t));
                }
                let part = run(s, sql, a, z)?;
                match &mut all {
                    Some(m) => {
                        m.rows.extend(part.rows);
                        m.seconds += part.seconds;
                    }
                    None => all = Some(part),
                }
                a = next;
            }
            return Ok(all.unwrap());
        }
        Err(e) => return Err(e),
    };
    if r.cut.is_some() {
        return Err(source::Error::Refused(
            "the SELECT gives over a million rows; is a join doubling them?".into(),
        ));
    }
    let mut rows: Vec<Vec<Value>> = (0..r.table.rows)
        .map(|i| r.table.columns.iter().map(|c| clean(&c.cells[i])).collect())
        .collect();
    Ok(Made {
        marks: crate::ditto::fill_rows(&mut rows),
        names: r.table.columns.iter().map(|c| c.name.clone()).collect(),
        rows,
        seconds: r.seconds,
    })
}
/// A date, also when the SELECT writes it as the workbook does (`05.07.2026`).
fn as_day(v: &Value) -> Option<NaiveDate> {
    v.as_date().or_else(|| match v {
        Value::Text(t) => text_date(t, false),
        _ => None,
    })
}
fn same(f: &Fld, y: &Value, x: &Value) -> bool {
    if f.is == Is::Date && y.as_date().is_some() {
        if let Value::Text(_) = x {
            return as_day(x) == y.as_date();
        }
    }
    agree(y, x, f.dec)
}

pub fn check(
    s: &mut dyn source::Source,
    raw: &Region,
    r: &Report,
    d: &Def,
    m: &mut Mask,
    examples: usize,
    values: &dyn Fn() -> Option<Values>,
) -> Res<Proof> {
    let values = Index(std::cell::OnceCell::new(), values);
    let mut reg = Reg::new(raw);
    let kept = aside(&mut reg, r);
    let n = reg.n();
    let heads: Vec<String> = reg.f.iter().map(|f| f.heading.clone()).collect();
    let field = |h: &str| same_name(h, heads.iter().map(|h| h.as_str()));
    if let Some((h, ..)) = d.columns.iter().find(|c| field(&c.0).is_none()) {
        return Err(format!(
            "the workbook has no heading \"{h}\"; it has: {}",
            reg.f
                .iter()
                .map(|f| f.heading.as_str())
                .collect::<Vec<_>>()
                .join(" | ")
        ));
    }
    // the report date is the one the definition names; the lines kept aside stay the same
    let (mut day, mut cut) = (r.day.clone(), r.cut);
    let named = d.day.as_deref().and_then(field);
    if let Some(i) = named.filter(|i| reg.f[*i].is == Is::Date && Some(*i) != reg.day) {
        reg.set_day(Some(i));
        day = Some(heads[i].clone());
        cut = r.cut.and_then(|_| new_cut(&reg.d, &kept));
    }
    // written once for several lines
    if let Some(i) = reg.day {
        for l in 1..n {
            if reg.d[l].is_none() && reg.f[i].y[l].is_blank() && reg.sheet(l) == reg.sheet(l - 1) {
                reg.d[l] = reg.d[l - 1];
            }
        }
    }
    let mut verdicts: Vec<Option<Verdict>> = vec![None; reg.f.len()];
    for (h, v, _) in &d.columns {
        verdicts[field(h).unwrap()] = Some(v.clone());
    }
    let selects = verdicts.iter().flatten().any(|v| v.selects());

    // the dates the workbook covers, whatever single dates were mistyped
    let far = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
    let (mut from, mut to) = (far(1990, 1, 1), far(2099, 12, 31));
    let dates = span_of(&reg);
    let odd = |l: usize| dates.as_ref().is_some_and(|s| s.odd[l]);
    let mut days: Vec<NaiveDate> = (0..n)
        .filter(|l| !odd(*l))
        .filter_map(|l| reg.d[l])
        .collect();
    days.sort();
    let monthly = !days.is_empty() && days.iter().all(|d| d.day() == 1);
    if let Some(s) = &dates {
        (from, to) = (s.from, s.to);
        if monthly {
            to = to + Months::new(1) - Days::new(1);
        }
    }

    let mut out = String::new();
    let mut alarms: Vec<(alarm::Kind, String)> = vec![];
    let mut made = Made {
        names: vec![],
        rows: vec![],
        seconds: 0.0,
        marks: vec![],
    };
    if d.sql.is_empty() && verdicts.contains(&Some(Verdict::Open)) {
        return Err(format!(
            "nothing to check yet: write reports/{}.sql and give the headings their verdicts",
            r.name
        ));
    }
    if selects {
        if d.sql.is_empty() {
            return Err("columns are said to come from the database, but there is no .sql".into());
        }
        m.allow(&d.shown, false)?;
        made = run(s, &d.sql, from, to).map_err(|e| problem(&e, m, &d.shown, &d.sql))?;
        for (i, n) in made.names.iter_mut().enumerate() {
            *n = column_name(n, i, &d.shown, m);
        }
    }
    let col_of = |h: &str| same_name(h, made.names.iter().map(|s| s.as_str()));
    let at: Vec<Option<usize>> = reg.f.iter().map(|f| col_of(&f.heading)).collect();
    let mut lacking: Vec<&str> = vec![];
    for (i, v) in verdicts.iter().enumerate() {
        if v.as_ref().is_some_and(|v| v.selects()) && at[i].is_none() {
            lacking.push(&reg.f[i].heading);
        }
    }
    if !lacking.is_empty() {
        return Err(format!(
            "the SELECT has no column named {}; it has: {}",
            lacking.join(" | "),
            made.names.join(" | ")
        ));
    }

    // the report date of each row made
    let day_name = d.day.clone().or_else(|| day.clone());
    let day_col = day_name
        .as_deref()
        .and_then(col_of)
        .or_else(|| col_of("report date"));
    if selects && day.is_some() && day_col.is_none() {
        return Err(format!(
            "the SELECT must give the report date, in a column named \"{}\"",
            day_name.unwrap_or_default()
        ));
    }
    let made_day: Vec<Option<NaiveDate>> = made
        .rows
        .iter()
        .map(|x| {
            let d = as_day(&x[day_col?])?;
            Some(if monthly { d.with_day(1)? } else { d })
        })
        .collect();
    if selects && day.is_some() && made_day.iter().any(|d| d.is_none()) {
        return Err("the report date is empty or no date on some rows of the SELECT".into());
    }
    let outside = made_day
        .iter()
        .flatten()
        .filter(|d| **d < from || **d > to)
        .count();
    if outside > 0 {
        alarms.push((
            alarm::Kind::Note,
            format!("{outside} rows have a report date outside the days asked for: :from and :to must limit the report date itself"),
        ));
    }

    // key
    let mut keys: Vec<usize> = vec![];
    for k in &d.key {
        let f = field(k).ok_or(format!("key: the workbook has no heading \"{k}\""))?;
        if at[f].is_none() {
            return Err(format!("key: the SELECT has no column \"{k}\""));
        }
        keys.push(f);
    }
    if selects && keys.is_empty() {
        return Err("key is missing: the headings that tell one line from another".into());
    }
    let cols: Vec<usize> = (0..reg.f.len())
        .filter(|i| at[*i].is_some() && verdicts[*i].as_ref().is_some_and(|v| v.selects()))
        .collect();
    let lines: Vec<usize> = (0..n).collect();
    let (pairs, twice) = if selects {
        pair(&reg, &lines, &made, &made_day, &keys, &cols, &at)
    } else {
        (vec![], 0)
    };
    let mut line_of: HashMap<usize, usize> = HashMap::new();
    pairs.iter().for_each(|(l, x)| {
        line_of.insert(*x, *l);
    });
    let paired: HashSet<usize> = pairs.iter().map(|p| p.0).collect();
    let late = |x: usize| match cut {
        Some(c) => made_day[x].is_none_or(|d| d >= c),
        None => true,
    };

    // rows
    let mut rows = RowsResult::default();
    for l in &lines {
        if kept[*l] {
            &mut rows.kept
        } else {
            &mut rows.open
        }
        .add(paired.contains(l));
    }
    let extra: Vec<usize> = (0..made.rows.len())
        .filter(|x| !line_of.contains_key(x))
        .collect();
    // rows the workbook lacks count only on dates it covers
    let mut counts: BTreeMap<NaiveDate, Count> = BTreeMap::new();
    for d in made_day.iter().flatten() {
        counts.entry(*d).or_default().made += 1;
    }
    let mut row_day: HashMap<usize, Option<NaiveDate>> = HashMap::new();
    for (l, x) in &pairs {
        row_day.insert(*l, made_day[*x]);
        if let Some(d) = made_day[*x] {
            counts.entry(d).or_default().both += 1;
        }
    }
    for l in (0..n).filter(|l| !odd(*l)) {
        let Some(d) = reg.d[l] else { continue };
        let c = counts.entry(d).or_default();
        c.said += 1;
        c.sure += match row_day.get(&l) {
            Some(x) => *x == Some(d),
            // its row was not found: the lines around it speak for its date, or they do not
            None => true,
        } as usize;
    }
    let cover = Cover::new(&counts, monthly, cut);
    let (beyond_book, forgotten): (Vec<usize>, Vec<usize>) = extra
        .iter()
        .partition(|x| made_day[**x].is_some_and(|d| cover.skips(d)));
    rows.not_covered = beyond_book.len();
    rows.kept_extra = forgotten.iter().filter(|x| late(**x)).count();
    rows.open_extra = forgotten.len() - rows.kept_extra;
    // days across: a day without figures is an empty cell there, no line; such a row says nothing about a filter
    let mut shown = forgotten.clone();
    if let Layout::Cross { measures } = &raw.layout {
        let own: Vec<usize> = (measures.iter()).filter_map(|h| at[field(h)?]).collect();
        shown.retain(|x| own.is_empty() || own.iter().any(|c| !made.rows[*x][*c].is_blank()));
    }
    // do they belong to a few codes or documents?
    let lost_lines: Vec<usize> = (lines.iter().copied())
        .filter(|l| !paired.contains(l) && !odd(*l))
        .collect();
    let few_rows = (selects && !d.rows_by_people && lost_lines.len() + shown.len() >= 3)
        .then(|| {
            let of = |i: &usize| {
                let x = at[*i].unwrap();
                let row = |q: &usize| key(&made.rows[*q][x]);
                (pairs.iter().map(|p| row(&p.1)))
                    .chain(lost_lines.iter().map(|l| reg.f[*i].keys[*l]))
                    .chain(shown.iter().map(row))
                    .collect()
            };
            let groups: Vec<whose::Group> = (cols.iter())
                .filter(|i| reg.f[**i].is != Is::Date && !reg.f[**i].derived)
                .map(|i| whose::Group {
                    field: *i,
                    key: keys.contains(i),
                    of: of(i),
                })
                .collect();
            let n = lost_lines.len() + shown.len();
            let bad: Vec<bool> = (0..pairs.len() + n).map(|i| i >= pairs.len()).collect();
            let day: Vec<_> = (pairs.iter().map(|p| made_day[p.1]))
                .chain(lost_lines.iter().map(|l| reg.d[*l]))
                .chain(shown.iter().map(|x| made_day[*x]))
                .collect();
            whose::whose(&groups, &bad, &day, cut)
        })
        .flatten();
    let who_of = |f: &whose::Few, x: usize| key(&made.rows[x][at[f.field].unwrap()]);
    // documents people forgot for many days, or codes that were right before: judged by the others
    let apart_from = few_rows.as_ref().filter(|f| {
        let mine = |l: &&usize| f.has(&reg.f[f.field].keys[**l]);
        let n = lines.iter().filter(mine).count()
            + shown.iter().filter(|x| f.has(&who_of(f, **x))).count();
        match f.papers {
            true => f.values.len() * 20 <= f.of,
            false => f.values.iter().all(|v| v.before >= 3 || v.new) && n * 8 <= lines.len(),
        }
    });
    // a trait must be shared by documents, not by the lines of one
    let mut least = 2;
    let all_shown = shown.clone();
    if let Some(f) = apart_from {
        if f.papers {
            let mut had = HashSet::new();
            shown.retain(|x| had.insert(who_of(f, *x)));
            least = 3;
        } else {
            shown.retain(|x| !f.has(&who_of(f, *x)));
        }
    }
    // what is wrong for a few codes does not speak for the others
    let codes = apart_from.filter(|f| !f.papers);
    let others: Vec<usize> = (forgotten.iter().copied())
        .filter(|x| codes.is_none_or(|f| !f.has(&who_of(f, *x))))
        .collect();
    let mut tied = None;
    // the sheets, or the ends of the period, may show that the book goes by another date
    if selects && !monthly && !reg.day.is_some_and(|f| reg.f[f].derived) {
        let by_book = d.day.as_deref().is_none_or(|h| field(h).is_some());
        let own: Vec<Option<NaiveDate>> = match by_book {
            true => reg.d.clone(),
            false => (0..n).map(|l| *row_day.get(&l)?).collect(),
        };
        if let Some(b) = filed::by_sheets(&reg, &own) {
            tied = Some(format!(
                "the sheets go by {0}: {1}% of the lines have it in the month of their sheet, but only {2}% have {3} there. Make {0} the report date: day = \"{0}\", and filter by it",
                heads[b.field], b.inside.0 * 100 / b.of, b.inside.1 * 100 / b.of, day_name.clone().unwrap_or_default()
            ));
        }
        let edge = |d: NaiveDate| {
            cover
                .ends()
                .is_some_and(|(a, z)| (d - a).num_days() <= 7 || (z - d).num_days() <= 7)
        };
        let at_edge = |x: &usize| made_day[*x].is_some_and(edge);
        // with the days that are only partly written
        let part = |x: &&usize| made_day[**x].is_some_and(|d| counts[&d].both > 0);
        let bad: Vec<usize> = (others.iter())
            .chain(beyond_book.iter().filter(part))
            .copied()
            .filter(|x| at_edge(x))
            .collect();
        if tied.is_none() && !d.rows_by_people && bad.len() >= 3 && others.len() * 2 >= bad.len() {
            let good: Vec<usize> = pairs.iter().map(|p| p.1).filter(|x| at_edge(x)).collect();
            let items = of_rows(&made, &made_day, &at, &keys, &bad, &good, (from, to));
            let more = sides(s, values.get(), &items);
            if let Some(name) = filed::other_date(&items, &more) {
                tied = Some(format!(
                    "rows the workbook lacks stand at the ends of its period, and by {name} they lie before or after every line it has: the book goes by {name}, not by {}. Make it the report date and filter by it",
                    day_name.clone().unwrap_or_default()
                ));
            }
        }
        // no such date in sight, but what is wrong still stands at the ends
        if let (None, false, Some((a, z))) = (&tied, d.rows_by_people, cover.ends()) {
            let close = |d: NaiveDate| (d - a).num_days() < 3 || (z - d).num_days() < 3;
            let lost = (lost_lines.iter())
                .filter(|l| codes.is_none_or(|f| !f.has(&reg.f[f.field].keys[**l])));
            let wrong: Vec<NaiveDate> = (lost.filter_map(|l| reg.d[*l]))
                .chain(others.iter().filter_map(|x| made_day[*x]))
                .collect();
            let right: Vec<NaiveDate> = pairs.iter().filter_map(|p| made_day[p.1]).collect();
            let of = |v: &[NaiveDate]| v.iter().filter(|d| close(**d)).count();
            match filed::at_ends(of(&wrong), wrong.len(), of(&right), right.len()) {
                filed::Ends::Sure => tied = Some(format!(
                    "the lines that are missing or too many gather at the first and last days of the period: the book is filed by another date than {}. Look for a second date of the line, of its document or of its entry, and make it the report date",
                    day_name.clone().unwrap_or_default()
                )),
                filed::Ends::Likely => alarms.push((alarm::Kind::Note, format!(
                    "many of the lines that are missing or too many stand at the first and last days of the period: check whether the book is filed by another date than {}",
                    day_name.clone().unwrap_or_default()
                ))),
                filed::Ends::No => {}
            }
        }
    }
    if selects && !d.rows_by_people && shown.len() >= least && tied.is_none() {
        let part = |v: &[usize], kept: bool| -> Vec<usize> {
            v.iter().copied().filter(|x| late(*x) == kept).collect()
        };
        let good: Vec<usize> = pairs.iter().map(|p| p.1).collect();
        // the first row of a paper is in the workbook, the second is not
        let twin = |bad: &[usize], good: &[usize]| -> Option<String> {
            let all: Vec<usize> = good.iter().chain(bad).copied().collect();
            let is: Vec<bool> = (0..all.len()).map(|i| i >= good.len()).collect();
            let g: Vec<Vec<Key>> = (0..made.names.len())
                .map(|c| all.iter().map(|x| key(&made.rows[*x][c])).collect())
                .collect();
            seconds(&made.names, &g, &is).map(|c| made.names[c].clone())
        };
        // first what may be told: the open dates by themselves
        let (e, g) = (part(&shown, false), part(&good, false));
        let items = of_rows(&made, &made_day, &at, &keys, &e, &g, (from, to));
        tied = match twin(&e, &g) {
            Some(h) => Some(format!("nearly all extra rows are a second row of the same {h}, which the workbook has once: a join that doubles, or only the first counts")),
            None if e.len() >= least => {
                let more = sides(s, values.get(), &items);
                tie(&items, &more, true, m)
                    .map(|t| format!("{} have {}: a filter is missing", t.who("extra rows"), t.text))
            }
            None => None,
        };
        if tied.is_none() && rows.kept_extra > 0 && shown.len() > 1 {
            let items = of_rows(&made, &made_day, &at, &keys, &shown, &good, (from, to));
            let more = sides(s, values.get(), &items);
            let all = tie(&items, &more, true, m);
            if twin(&shown, &good).is_some() || all.is_some() {
                // what the extra rows of the open dates show by themselves may be named
                let which = Items::few(&shown, &good);
                let seen =
                    all.filter(|t| t.which.iter().filter(|i| !late(which[**i].1)).count() > 1);
                tied = Some(match seen {
                    Some(t) => format!("some extra rows have {}, and hardly a line that was found has it: a filter is missing", t.text),
                    None => "the extra rows, with those on the dates kept aside, have something in common: a filter is missing".into(),
                });
            }
        }
    }
    // lines the database has and the SELECT leaves out, by a filter too many
    let k = |l: usize| keys.iter().map(|k| reg.f[*k].keys[l]).collect::<Vec<_>>();
    let have: HashSet<Vec<Key>> = pairs.iter().map(|p| k(p.0)).collect();
    let once: Vec<usize> = lines
        .iter()
        .copied()
        .filter(|l| !paired.contains(l) && !have.contains(&k(*l)))
        .collect();
    let mut by_paper = HashSet::new();
    let once: Vec<usize> = match apart_from {
        None => once,
        Some(f) => (once.into_iter())
            .filter(|l| {
                let k = reg.f[f.field].keys[*l];
                if f.papers {
                    k == BLANK || by_paper.insert(k)
                } else {
                    !f.has(&k)
                }
            })
            .collect(),
    };
    let mut lost = None;
    if selects && !d.rows_by_people && once.len() > 2 {
        for whole in [false, true] {
            let part = |v: &mut dyn Iterator<Item = usize>| -> Vec<usize> {
                v.filter(|l| whole || !kept[*l]).collect()
            };
            let bad = part(&mut once.iter().copied());
            if lost.is_some() || bad.len() < 3 {
                continue;
            }
            let good = part(&mut pairs.iter().map(|p| p.0));
            let mut items = of_lines(&reg, &keys, &bad, &good, (from, to));
            let mut more = sides(s, values.get(), &items);
            // what the database does not have is no fault of the SELECT
            let there: Vec<bool> = (0..items.bad.len())
                .map(|i| !items.bad[i] || more.iter().any(|m| !m.rows[i].is_empty()))
                .collect();
            items.keep(&there, &mut more);
            lost = tie(&items, &more, false, m).map(|t| match whole {
                false => format!("the database has lines that the SELECT leaves out, and they have {}: a filter too many", t.text),
                true => "the lines the SELECT leaves out, with those on the dates kept aside, have something in common: a filter too many".to_string(),
            });
        }
    }
    // a few of them may be papers cancelled after they were written down: told, not refused
    let small = lost.take_if(|_| once.len() * 20 < lines.len());
    let share = |part: usize, of: usize| part as f64 / of.max(1) as f64;
    let amiss = |r: &RowsResult| -> Option<&'static str> {
        let (all, found) = (r.open.all + r.kept.all, r.open.right + r.kept.right);
        // much is known when there are many lines: then a few more may be amiss on the few dates kept aside
        let missing_ok =
            r.kept.holds(0.95) || all >= 100 && share(found, all) >= 0.95 && r.kept.rate() >= 0.9;
        let (e, held) = (r.kept_extra, r.kept.all);
        let extra = r.open_extra + r.kept_extra;
        let extra_ok = d.rows_by_people
            || share(e, held) <= 0.05
            || held >= 8 && e <= 1
            || all >= 100 && share(extra, all) <= 0.05 && share(e, held) <= 0.1;
        let open_ok = d.rows_by_people || share(r.open_extra, r.open.all) <= 0.1;
        if !missing_ok {
            Some("lines are missing on the dates kept aside")
        } else if !r.open.holds(0.85) {
            Some("lines are missing")
        } else if !extra_ok {
            Some("too many extra rows on the dates kept aside")
        } else if !open_ok {
            Some("too many extra rows on the open dates")
        } else {
            None
        }
    };
    let mut count = amiss(&rows);
    if let Some(f) = apart_from.filter(|_| count.is_some()) {
        // the same without them
        let mut r = RowsResult::default();
        for l in lines.iter().filter(|l| !f.has(&reg.f[f.field].keys[**l])) {
            let t = if kept[*l] { &mut r.kept } else { &mut r.open };
            t.add(paired.contains(l));
        }
        for x in forgotten.iter().filter(|x| !f.has(&who_of(f, **x))) {
            *(if late(*x) {
                &mut r.kept_extra
            } else {
                &mut r.open_extra
            }) += 1;
        }
        if r.kept.all * 2 >= rows.kept.all && amiss(&r).is_none() {
            count = None;
        }
    }
    let all = rows.open.all + rows.kept.all;
    let no = match (selects, tied.or(lost), count) {
        (false, ..) => Some("nothing comes from the database".into()),
        (_, Some(t), _) => Some(t),
        (_, _, Some(t)) => Some(t.into()),
        _ if cover.nothing_kept => Some(
            "the workbook covers too few of the dates kept aside to prove the rows (see below)"
                .into(),
        ),
        _ => None,
    };
    rows.ok = no.is_none();
    rows.why = no.unwrap_or_default();
    // whether a person may say yes to rows that are refused
    let mut near = selects
        && !cover.nothing_kept
        && rows.open.holds(0.85)
        && rows.kept.rate() >= 0.85
        && share(rows.open_extra + rows.kept_extra, all) <= 0.25;
    let mut doubts: Vec<Doubt> = vec![];
    let mut whose_rows = None;
    if let Some(f) = &few_rows {
        let x = at[f.field].unwrap();
        let of = |k: &Key| {
            let open = |l: &usize| !kept[*l] && reg.f[f.field].keys[*l] == *k;
            let v = made.rows.iter().map(|r| &r[x]).find(|v| key(v) == *k);
            let v = v.or_else(|| {
                lines
                    .iter()
                    .map(|l| &reg.f[f.field].y[*l])
                    .find(|v| key(v) == *k)
            });
            let seen = lines.iter().any(open)
                || all_shown.iter().any(|x| !late(*x) && who_of(f, *x) == *k);
            (v.cloned().unwrap_or_default(), seen)
        };
        let n = f.values.iter().map(|v| v.wrong).sum::<usize>();
        let sides = |k: &Key| {
            let few = lost_lines
                .iter()
                .filter(|l| reg.f[f.field].keys[**l] == *k)
                .count();
            let many = all_shown.iter().filter(|x| who_of(f, **x) == *k).count();
            match (few, many) {
                (0, n) => format!(" ({n} too many)"),
                (n, 0) => format!(" ({n} missing)"),
                (a, b) => format!(" ({a} missing, {b} too many)"),
            }
        };
        let (names, values) = names_of(f, &of, &sides, m);
        let h = &heads[f.field];
        let all = lost_lines.len() + all_shown.len();
        let what = format!("{n} of the {all} lines that are missing or too many");
        let codes = f.values.len();
        if !f.papers && f.values.iter().any(|v| v.still) {
            let day = f.from();
            let t = |names: &str| {
                format!("for {} {h}{names} the workbook has other lines than the database from {day} on: a new rule, or another code for the same? Ask the client", these(codes))
            };
            doubts.push(Doubt {
                heading: None,
                by: h.clone(),
                values,
                from: Some(day),
                text: t(""),
            });
            rows.doubt = Some(t(&format!(" ({names})")));
            whose_rows = Some(format!("{what} belong to {} {h}", these(codes)));
        } else {
            let text = format!("{what} belong to {} {h}: {names}. Forgotten there, or is there a reason? Ask the client", these(codes));
            whose_rows = Some(text);
        }
    }

    // does one day alone give the same rows?
    if selects && !days.is_empty() {
        let mut uniq = days.clone();
        uniq.dedup();
        if uniq.iter().any(|d| !cover.skips(*d)) {
            uniq.retain(|d| !cover.skips(*d));
        }
        let mut bad = vec![];
        let mut nothing = 0;
        for q in [uniq.len() / 3, uniq.len() / 2, uniq.len() - 1] {
            let a = uniq[q];
            let z = if monthly {
                a + Months::new(1) - Days::new(1)
            } else {
                a
            };
            let one = run(s, &d.sql, a, z).map_err(|e| problem(&e, m, &d.shown, &d.sql))?;
            let sum = |rows: &mut dyn Iterator<Item = &Vec<Value>>| {
                let mut k: Vec<Vec<Key>> = rows
                    // one day alone starts with the value, the whole goes on with a mark
                    .map(|r| {
                        let c = cols.iter().map(|c| at[*c].unwrap());
                        let c = c.filter(|c| !made.marks.contains(c));
                        c.map(|c| key(&r[c])).collect()
                    })
                    .collect();
                k.sort();
                k
            };
            let whole = sum(&mut (0..made.rows.len())
                .filter(|i| made_day[*i] == Some(a))
                .map(|i| &made.rows[i]));
            if whole != sum(&mut one.rows.iter()) && !bad.contains(&a) {
                bad.push(a);
                nothing += one.rows.is_empty() as usize;
            }
        }
        if !bad.is_empty() {
            rows.ok = false;
            near = false;
            rows.why =
                "one day alone gives other rows than the same day within a longer period".into();
            let shown: Vec<String> = bad
                .iter()
                .filter(|d| cut.is_none_or(|c| **d < c))
                .map(|d| d.to_string())
                .collect();
            alarms.push((
                alarm::Kind::Note,
                format!("asked for one {} alone, the SELECT gives other rows or values than within the whole period{}. The app asks for single days. {}",
                    if monthly { "month" } else { "day" },
                    if shown.is_empty() { String::new() } else { format!(" (try {})", shown.join(", ")) },
                    if nothing > 0 { "It gives nothing at all then: the date has a time in it, compare the day only" } else { "Work every value out from the row's own report date, not from :from or :to" }),
            ));
        }
    }

    // lists of exceptions
    let mut few: HashSet<Key> = HashSet::new();
    for (i, f) in reg.f.iter().enumerate() {
        if f.is != Is::Date
            && !f.derived
            && (keys.contains(&i) || f.distinct * 2 > f.filled && f.filled > 20)
        {
            let mut c: HashMap<Key, u32> = HashMap::new();
            f.keys
                .iter()
                .filter(|k| **k != BLANK)
                .for_each(|k| *c.entry(*k).or_default() += 1);
            few.extend(
                c.into_iter()
                    .filter(|x| x.1 <= 3 && f.distinct > 20)
                    .map(|x| x.0),
            );
        }
    }
    let listed = alarm::alarms(&d.sql, &few);
    let single = listed.iter().any(|a| a.0 == alarm::Kind::Lines);
    let own: Vec<(String, HashSet<Key>)> = reg
        .f
        .iter()
        .filter(|f| f.is == Is::Text && f.distinct >= 4)
        .map(|f| {
            let v = (0..n).filter(|l| !kept[*l]).map(|l| f.keys[l]);
            (f.heading.clone(), v.filter(|k| *k != BLANK).collect())
        })
        .collect();
    let copied = alarm::copied(&d.sql, &own);
    if selects && (single || !copied.is_empty() || listed.iter().any(|a| a.0 == alarm::Kind::List))
    {
        rows.ok = false;
        near = false;
        rows.why = "a list stands where a rule should be".into();
    }
    alarms.extend(listed);
    alarms.extend(copied.into_iter().map(|t| (alarm::Kind::List, t)));
    if twice * 50 > lines.len() {
        alarms.push((
            alarm::Kind::Note,
            format!(
                "{twice} lines of the workbook have the same key as another; add a heading to key"
            ),
        ));
    }

    // what an empty cell means
    let mut unfilled: Vec<HashSet<usize>> = vec![HashSet::new(); reg.f.len()];
    let mut above: Vec<HashMap<usize, usize>> = vec![HashMap::new(); reg.f.len()];
    let mut habits: Vec<String> = vec![];
    if !made.marks.is_empty() {
        let c: Vec<&str> = made.marks.iter().map(|c| made.names[*c].as_str()).collect();
        habits.push(format!(
            "the SELECT itself writes ditto marks in {}; they count as the value above. Give the value on every line",
            c.join(" | ")
        ));
    }
    let sheets = |v: &[String]| match v.len() {
        1 => format!("on sheet {}", v[0]),
        n => format!("on {n} sheets ({}, ...)", v[0]),
    };
    for i in &cols {
        let seen: Vec<At> = pairs
            .iter()
            .map(|(l, x)| At {
                line: *l,
                made: &made.rows[*x][at[*i].unwrap()],
            })
            .collect();
        let h = habit(&reg, *i, &seen, &|y, x| same(&reg.f[*i], y, x));
        if !h.once.is_empty() {
            habits.push(format!(
                "{}: {} the workbook writes it once and leaves the lines below empty; empty counts as the value above. Let the SELECT give it on every line",
                heads[*i],
                sheets(&h.once)
            ));
        }
        for (l, head, v) in h.above {
            above[*i].insert(l, head);
            reg.f[*i].keys[l] = key(&v);
            reg.f[*i].y[l] = v;
        }
        if !h.empty.is_empty() {
            habits.push(format!(
                "{}: {} it is empty or not there; those lines are not compared, whatever the SELECT gives",
                heads[*i],
                sheets(&h.empty)
            ));
            let none = on(&reg, &h.empty, 0..n);
            unfilled[*i] = none;
        }
    }

    // columns
    let began = std::time::Instant::now();
    let mut columns = vec![];
    let mut notes: Vec<String> = vec![];
    let mut all_differences = String::from("heading\tat\tdate\tkey\tworkbook\tselect\n");
    for (i, f) in reg.f.iter().enumerate() {
        let mut c = ColumnResult {
            heading: f.heading.clone(),
            verdict: verdicts[i].clone(),
            open: Tally::default(),
            kept: Tally::default(),
            beyond: 1.0,
            say: Say::NotSure,
            why: String::new(),
            words: None,
            explained: 0,
            doubt: None,
        };
        let Some(v) = &verdicts[i] else {
            c.why = "no verdict yet".into();
            columns.push(c);
            continue;
        };
        let count = |c: &mut ColumnResult, l: usize, ok: bool| {
            if kept[l] { &mut c.kept } else { &mut c.open }.add(ok)
        };
        match v {
            Verdict::Sql | Verdict::First => {
                let x = at[i].unwrap();
                // one cell that stands for many lines (a name beside 31 days) counts once
                let cell = cells(&reg, i, &above[i]);
                let mut had = HashSet::new();
                let once: Vec<Pair> = pairs
                    .iter()
                    .filter(|(l, _)| !unfilled[i].contains(l))
                    .filter(|(l, q)| had.insert((cell[*l], kept[*l], key(&made.rows[*q][x]))))
                    .copied()
                    .collect();
                for (l, q) in &once {
                    count(&mut c, *l, same(f, &f.y[*l], &made.rows[*q][x]));
                }
                let there: Vec<Pair> = pairs
                    .iter()
                    .filter(|p| !unfilled[i].contains(&p.0))
                    .copied()
                    .collect();
                let right = there
                    .iter()
                    .filter(|(l, q)| same(f, &f.y[*l], &made.rows[*q][x]));
                c.beyond = beyond(f, &there, &made, x, right.count() as f64);
                let mut seen: Vec<Seen> = once
                    .iter()
                    .map(|(l, q)| Seen {
                        line: cell[*l],
                        book: &f.y[*l],
                        made: &made.rows[*q][x],
                        ok: same(f, &f.y[*l], &made.rows[*q][x]),
                        kept: kept[*l],
                        other: false,
                    })
                    .collect();
                // a slip, or another date of the same row? Asked only where it matters
                let misses: Vec<usize> = (0..seen.len())
                    .filter(|k| seen[*k].kept && !seen[*k].ok)
                    .collect();
                if f.is == Is::Date
                    && !misses.is_empty()
                    && !c.kept.holds(0.95)
                    && c.kept.rate() >= 0.75
                    && c.open.holds(0.9)
                {
                    let good: Vec<usize> = (once.iter().zip(&seen))
                        .filter(|x| x.1.ok)
                        .map(|x| x.0 .1)
                        .collect();
                    let bad: Vec<usize> = misses.iter().map(|k| once[*k].1).collect();
                    let items = of_rows(&made, &made_day, &at, &keys, &bad, &good, (from, to));
                    let more = sides(s, values.get(), &items);
                    let said: HashMap<usize, NaiveDate> = misses
                        .iter()
                        .filter_map(|k| Some((once[*k].1, seen[*k].book.as_date()?)))
                        .collect();
                    let is = filed::other_dates(&items, &more, &Items::few(&bad, &good), &said);
                    for k in misses {
                        seen[k].other = is.contains(&once[k].1);
                    }
                }
                let tied = |c: &[usize]| {
                    let l: Vec<usize> = c
                        .iter()
                        .filter_map(|c| cell.iter().position(|x| x == c))
                        .collect();
                    lines_tied(&reg, &l, &lines, i)
                };
                let how = look(f, &seen, &tied);
                c.explained = how.explained;
                judge(&mut c, v == &Verdict::First, single, how);
                if v == &Verdict::Sql && !single {
                    codes_apart(
                        &mut c,
                        &reg,
                        i,
                        &once,
                        &seen,
                        (&made, &made_day, &at, &keys, cut),
                        &tied,
                        few_rows.as_ref().filter(|_| rows.doubt.is_some()),
                        &mut doubts,
                        m,
                    );
                }
                let asked = d.ask.iter().find(|a| field(&a.0) == Some(i));
                if c.say == Say::NotSure && !single && v == &Verdict::Sql && c.open.holds(0.95) {
                    let cells: Vec<words::Cell> = (seen.iter().zip(&once))
                        .map(|(s, p)| words::Cell {
                            day: reg.d[p.0],
                            book: s.book,
                            made: s.made,
                            ok: s.ok,
                            kept: s.kept,
                        })
                        .collect();
                    c.words = (f.is == Is::Text).then(|| words::find(&cells)).flatten();
                    if c.words.is_some() {
                        c.say = Say::Waits;
                        c.why = "on the dates kept aside the workbook writes other words for the same values, one for each. Leave the SELECT as it is; ask the client which words to write from now on (the app shows the administrator the new words)".into();
                    }
                }
                if c.say == Say::NotSure && how.count && !single && c.beyond >= 0.8 {
                    let near = c.open.rate() >= 0.9 && c.kept.rate() >= 0.85;
                    match asked.filter(|_| near && v == &Verdict::Sql) {
                        Some(a) => {
                            c.say = Say::Waits;
                            c.why =
                                format!("the misses look like miscounts; ask the client: {}", a.1);
                        }
                        None => {
                            c.why += "; they look like miscounts (small, up and down, scattered)";
                            if near {
                                c.why += ": if nothing else explains them, say so and ask the client: { is = \"sql\", ask = \"the question\" }";
                            }
                        }
                    }
                }
                if c.say == Say::NotSure
                    && c.why.starts_with("nearly always the same")
                    && c.open.right + c.kept.right == c.open.all + c.kept.all
                {
                    if let Some(k) = day_col.filter(|_| f.is == Is::Date) {
                        // one month in the whole workbook: do the months beside it give their own?
                        if month_moves(s, &d.sql, (from, to), k, x) {
                            c.say = Say::Accepted;
                            c.beyond = 1.0;
                            c.why = "the month of the report date; the workbook has only one month, but the SELECT gives others for the months beside it".into();
                        }
                    }
                }
                if c.say == Say::NotSure && c.why.starts_with("nearly always the same") {
                    match changes(f, &seen) {
                        Changes::Told(k) => {
                            c.say = Say::Accepted;
                            c.beyond = 1.0;
                            c.why = format!("nearly always the same value, but the SELECT gives each of the {k} others too");
                        }
                        Changes::Other => {}
                        Changes::Never => match asked.filter(|_| v == &Verdict::Sql) {
                            Some(a) => {
                                c.say = Say::Waits;
                                c.why = format!(
                                    "always the same value so far; ask the client: {}",
                                    a.1
                                );
                            }
                            None => {
                                c.why = "always the same value so far, in the workbook and in the SELECT: these lines cannot tell a rule from a constant. Say constant, or ask the client when it changes: { is = \"sql\", ask = \"the question\" }".into();
                            }
                        },
                    }
                }
                // a question settles what these lines cannot; the app waits for the answer
                if let Some(a) = asked.filter(|_| {
                    let short = c.kept.all < 3 && c.open.all >= 3 && c.open.holds(0.95);
                    let near = c.open.holds(0.9) && c.kept.rate() >= 0.75 && c.beyond >= 0.75;
                    let sql = v == &Verdict::Sql && c.say == Say::NotSure;
                    sql && !single && !how.step && (short || near)
                }) {
                    c.say = Say::Waits;
                    c.why += &format!("; ask the client: {}", a.1);
                }
                if c.say == Say::NotSure {
                    let all: Vec<(NaiveDate, bool)> = seen
                        .iter()
                        .zip(&once)
                        .filter_map(|(s, p)| Some((reg.d[p.0]?, s.ok)))
                        .collect();
                    if let Some((a, z)) = spell(&all) {
                        c.why += &format!("; wrong only from {a} to {z} and right again after it: a rule that changed and changed back?");
                    }
                }
                let bad: Vec<Pair> = once
                    .iter()
                    .zip(&seen)
                    .filter(|(_, s)| !s.kept && !s.ok)
                    .map(|(p, _)| *p)
                    .collect();
                let am = m.factor.is_some()
                    && (amounts(&f.y) || amounts(made.rows.iter().map(|r| &r[x])));
                let one = |s: String| s.replace(['\t', '\n', '\r'], " ");
                for (l, q) in &bad {
                    all_differences += &format!(
                        "{}\t{}\t{}\t{}\t{}\t{}\n",
                        f.heading,
                        reg.at(i, *l),
                        reg.d[*l].map_or(String::new(), |d| d.to_string()),
                        keys.iter()
                            .map(|k| m.value(&reg.f[*k].y[*l], false))
                            .collect::<Vec<_>>()
                            .join(" | "),
                        one(m.value(&f.y[*l], am)),
                        one(m.value(&made.rows[*q][x], am))
                    );
                }
                // two codes that are one number once their zeros are gone
                let (n_zero, form, two) = zeros(f, &seen, made.rows.iter().map(|r| &r[x]));
                if two && v == &Verdict::Sql {
                    c.say = Say::NotSure;
                    c.why = "codes that differ only by leading zeros are two codes in the SELECT; the workbook cannot tell them apart".into();
                } else if let Some((y, z)) = form.filter(|_| n_zero * 50 > seen.len()) {
                    let (y, z) = (m.value(y, false), m.value(z, false));
                    alarms.push((
                        alarm::Kind::Note,
                        format!("{}: the workbook writes {y} where the SELECT gives {z} (leading zeros). They count as the same, but the report must look as before: give the form of the workbook", f.heading),
                    ));
                }
                accept::guard(&mut c);
                let settled = v == &Verdict::Sql && c.say != Say::NotSure;
                if !bad.is_empty() && (!settled || bad.len() >= 4) {
                    let mut t = differences(
                        &reg, i, &there, &bad, &made, x, &kept, &keys, m, examples, settled,
                    );
                    let open: Vec<Pair> = there.iter().filter(|p| !kept[p.0]).copied().collect();
                    let wrong: HashSet<Pair> = bad.iter().copied().collect();
                    if f.is == Is::Date {
                        let by = |k: i64| -> (Vec<usize>, Vec<usize>) {
                            let step = |p: &&Pair| {
                                let (y, v) = (f.y[p.0].as_date(), as_day(&made.rows[p.1][x]));
                                y.zip(v).map(|(y, v)| (y - v).num_days())
                            };
                            let of = |k: i64| open.iter().filter(move |p| step(p) == Some(k));
                            (of(k).map(|p| p.1).collect(), of(0).map(|p| p.1).collect())
                        };
                        for k in [1, -1] {
                            let (b, g) = by(k);
                            if b.len() < 3 || b.len() * 2 < bad.len() {
                                continue;
                            }
                            let side = if k > 0 { "after" } else { "before" };
                            let on: HashSet<_> = b
                                .iter()
                                .filter_map(|q| as_day(&made.rows[*q][x]))
                                .map(|d| d.weekday())
                                .collect();
                            let same_day = |w| {
                                let of = |q: &&usize| {
                                    as_day(&made.rows[**q][x]).is_some_and(|d| d.weekday() == w)
                                };
                                g.iter().filter(of).count() * 10 <= g.len()
                            };
                            if on.len() == 1 && same_day(*on.iter().next().unwrap()) {
                                t += &format!(
                                    "  -> {} rows of a {} stand under the day {side}\n",
                                    b.len(),
                                    hint::weekday(*on.iter().next().unwrap())
                                );
                                continue;
                            }
                            let items = of_rows(&made, &made_day, &at, &keys, &b, &g, (from, to));
                            let more = sides(s, values.get(), &items);
                            if let Some((name, late, h)) = cut_off(&items, &more) {
                                t += &format!(
                                    "  -> {} rows stand under the day {side}: those with {name} {} {h}\n",
                                    b.len(),
                                    if late { "from" } else { "before" }
                                );
                            }
                        }
                    }
                    {
                        let names: Vec<String> = heads.clone();
                        let of = |v: &[Pair]| -> Vec<Vec<Key>> {
                            let one = |(j, f): (usize, &Fld)| {
                                let own = j == i || Some(j) == reg.day || f.dec > 0;
                                v.iter()
                                    .map(|p| if own { BLANK } else { f.keys[p.0] })
                                    .collect()
                            };
                            reg.f.iter().enumerate().map(one).collect()
                        };
                        let mut order = there.clone();
                        order.sort_by_key(|p| (reg.d[p.0], p.0));
                        let is: Vec<bool> = open.iter().map(|p| wrong.contains(p)).collect();
                        let all: Vec<Option<bool>> = (order.iter())
                            .map(|p| (!kept[p.0]).then(|| wrong.contains(p)))
                            .collect();
                        // a rule that is right on nearly all lines: only what can hardly be chance
                        let sure = |p: f64| !settled || p < 1e-4;
                        if let Some(h) = seconds(&names, &of(&open), &is).filter(|_| !settled) {
                            t += &format!(
                                "  -> nearly all are the second line, or a later one, of the same {}\n",
                                heads[h]
                            );
                        } else if let Some((_, h, k)) =
                            crate::ties::lasts(&of(&order), &all).filter(|x| sure(x.0))
                        {
                            t += &format!(
                                "  -> {k} of them are the last line of the same {}: a rule of its own for the last one?\n",
                                heads[h]
                            );
                        } else if !t.contains("nearly all have") && began.elapsed().as_secs() < 30 {
                            let part = |w: bool| -> Vec<usize> {
                                let v = open.iter().filter(|p| wrong.contains(p) == w);
                                v.map(|p| p.1).collect()
                            };
                            let items = of_rows(
                                &made,
                                &made_day,
                                &at,
                                &keys,
                                &part(true),
                                &part(false),
                                (from, to),
                            );
                            let more = sides(s, values.get(), &items);
                            if let Some(h) = tie(&items, &more, settled, m).filter(|h| sure(h.p)) {
                                let who = match h.hits * 10 >= h.of * 9 {
                                    true => "nearly all".to_string(),
                                    false => format!("{} of the {}", h.hits, h.of),
                                };
                                t += &format!("  -> {who} have {}\n", h.text);
                            }
                        }
                    }
                    // mistakes of people differ from each other: a pattern means a wrong rule nearby
                    if settled && t.lines().any(|l| l.starts_with("  ->")) {
                        c.why = "but its differences have something in common, see below: is another rule nearer?".into();
                    }
                    if !settled || !c.why.is_empty() {
                        notes.push(t);
                    }
                }
            }
            Verdict::Formula => {
                let own = &raw.fields[i];
                let with = own.formula.as_ref().map_or(0.0, |f| f.1);
                if with >= 0.5 || matches!(f.known, Some(Source::Formula(_))) {
                    c.say = Say::Accepted;
                    c.why = format!("{:.0}% of the cells hold it", with * 100.0);
                } else {
                    c.why =
                        "the cells hold values, not a formula: work it out in the SELECT".into();
                }
            }
            Verdict::Typed => {
                c.say = Say::Accepted;
                c.beyond = 0.0;
            }
            Verdict::Open => c.why = "no verdict yet".into(),
            Verdict::Blank => {
                for l in 0..n {
                    count(&mut c, l, f.y[l].is_blank());
                }
                accept_plain(&mut c, "the column is not empty");
            }
            Verdict::Constant(want) => {
                for l in 0..n {
                    count(&mut c, l, same(f, &f.y[l], want));
                }
                accept_plain(&mut c, "the workbook often says something else");
            }
            Verdict::Running(restart) => {
                let by = restart.as_deref().and_then(field);
                let mut want = 0.0;
                for l in 0..n {
                    let again = l > 0
                        && match (restart, by) {
                            (_, Some(b)) => reg.f[b].keys[l] != reg.f[b].keys[l - 1],
                            (Some(_), None) => reg.sheet(l) != reg.sheet(l - 1),
                            _ => false,
                        };
                    want = if again { 1.0 } else { want + 1.0 };
                    let y = number(&f.y[l]);
                    // after a slip count on from what is written
                    count(&mut c, l, y == Some(want));
                    want = y.unwrap_or(want);
                }
                accept_plain(&mut c, "the numbers do not count 1, 2, 3");
            }
        }
        accept::guard(&mut c);
        columns.push(c);
    }

    // what it says
    let who = |b: bool| if b { "ACCEPTED" } else { "NOT ACCEPTED" };
    out += &format!("== {}  ({})\n", r.name, raw.id);
    if selects {
        out += &format!(
            "SELECT gave {} rows for {from} to {to} in {:.1} s\n",
            made.rows.len(),
            made.seconds
        );
        if made.seconds > 5.0 {
            out += "slow: group the child tables first (WITH ... GROUP BY) and then join, instead of a SELECT per line\n";
        }
        out +=
            &format!(
            "rows  open: {} of {} lines found, {} extra | kept aside: {} found, {} extra | {}{}\n",
            rows.open.right,
            rows.open.all,
            rows.open_extra,
            rows.kept.percent(),
            Tally { right: rows.kept_extra, all: rows.kept.all.max(rows.kept_extra) }.percent(),
            who(rows.ok),
            if rows.ok { String::new() } else { format!(": {}", rows.why) }
        );
        if near && !rows.ok {
            out += "The columns are judged on the lines that were found and wait for the rows: ";
            out += &match &d.rows_ask {
                Some(q) => format!("they are used once an administrator has said yes to: {q}\n"),
                None => "find the reason; if only the client knows it, add rows_ask = \"the question\" to the definition\n".to_string(),
            };
        }
        if rows.not_covered > 0 {
            out += "Dates the workbook does not cover; they count neither way:\n";
            for t in cover.told(monthly) {
                out += &format!("  {t}\n");
            }
        }
        if let Some(t) = &whose_rows {
            out += &match rows.doubt.as_ref().filter(|_| rows.ok) {
                Some(q) => format!("ASK {t}. The rows are accepted for the others; {q}.\n"),
                None => format!("NOTE {t}.\n"),
            };
        } else if rows.ok && whose_rows.is_none() && !d.rows_by_people && !forgotten.is_empty() {
            out += &format!(
                "{} rows of the database are not in the workbook ({:.1}%). They are few and nothing ties them together, so they pass as forgotten lines: ask the client.\n",
                forgotten.len(),
                100.0 * share(forgotten.len(), all)
            );
        }
    }
    out += &format!(
        "{:<28} {:<9} {:>16} {:>6} {:>7}  result\n",
        "heading", "verdict", "open", "kept", "beyond"
    );
    for c in &columns {
        let v = c.verdict.as_ref();
        let checked = c.open.all + c.kept.all > 0;
        let typed = v == Some(&Verdict::Typed);
        out += &format!(
            "{:<28} {:<9} {:>16} {:>6} {:>7}  {}{}\n",
            short(&c.heading),
            v.map_or("?", |v| v.word()),
            if checked {
                format!("{}/{} {}", c.open.right, c.open.all, c.open.percent())
            } else {
                "-".into()
            },
            c.kept.percent(),
            if v.is_some_and(|v| v.selects()) {
                format!("{:.2}", c.beyond)
            } else {
                "-".into()
            },
            if typed {
                "typed"
            } else {
                match c.say {
                    Say::Accepted => "ACCEPTED",
                    Say::Waits => "WAITS FOR AN ANSWER",
                    Say::NotSure => "NOT SURE",
                }
            },
            match (&c.doubt, c.why.is_empty()) {
                (Some(t), _) if c.say == Say::Accepted => format!(" FOR THE OTHERS: {t}"),
                (_, true) => String::new(),
                _ => format!(": {}", c.why),
            }
        );
    }
    if let Some(t) = small {
        out += &format!("NOTE {t}, or they changed after they were written down. They are few, so they pass: ask the client.\n");
    }
    for h in &habits {
        out += &format!("NOTE {h}.\n");
    }
    for (_, a) in &alarms {
        out += &format!("ALARM {}\n", m.alarm(a, &d.shown));
    }
    if examples > 0 && selects {
        let left: Vec<usize> = lines
            .iter()
            .copied()
            .filter(|l| !kept[*l] && !paired.contains(l))
            .collect();
        if !left.is_empty() {
            out += &format!(
                "Lines of the workbook the SELECT does not give ({} on open dates):\n",
                left.len()
            );
            for l in left.iter().take(examples) {
                out += &format!("  {}  {}\n", place(&reg, *l), tell_line(&reg, *l, &keys, m));
            }
            out += &common(
                &reg,
                &left,
                &lines
                    .iter()
                    .copied()
                    .filter(|l| !kept[*l])
                    .collect::<Vec<_>>(),
                usize::MAX,
                m,
                false,
            );
            let g: Vec<usize> = pairs.iter().map(|p| p.0).filter(|l| !kept[*l]).collect();
            let k = |l: usize| keys.iter().map(|k| reg.f[*k].keys[l]).collect::<Vec<_>>();
            let have: HashSet<Vec<Key>> = g.iter().map(|l| k(*l)).collect();
            let twice = left.iter().filter(|l| have.contains(&k(**l))).count();
            if twice > 0 {
                out += &format!("  -> {twice} of them stand twice in the workbook (the same key as a line that was found): leave them\n");
            }
            if left.len() - twice > 2 {
                let open: Vec<usize> = lines.iter().copied().filter(|l| !kept[*l]).collect();
                let g: Vec<Vec<Key>> = (0..reg.f.len())
                    .map(|j| {
                        // amounts and measures are the same by chance
                        let own = Some(j) == reg.day || keys == [j] || reg.f[j].dec > 0;
                        open.iter()
                            .map(|l| if own { BLANK } else { reg.f[j].keys[*l] })
                            .collect()
                    })
                    .collect();
                let is: Vec<bool> = open
                    .iter()
                    .map(|l| !paired.contains(l) && !have.contains(&k(*l)))
                    .collect();
                if let Some(h) = seconds(&heads, &g, &is) {
                    out += &format!("  -> nearly all are the second line, or a later one, of the same {}: the SELECT gives one row for it\n", heads[h]);
                }
            }
        }
        let more: Vec<usize> = forgotten.iter().copied().filter(|x| !late(*x)).collect();
        if !more.is_empty() && !d.rows_by_people {
            out += &format!(
                "Rows of the SELECT that the workbook does not have ({} on open dates):\n",
                more.len()
            );
            for x in more.iter().take(examples) {
                let k: Vec<String> = keys
                    .iter()
                    .map(|k| {
                        format!(
                            "{}={}",
                            reg.f[*k].heading,
                            m.value(&made.rows[*x][at[*k].unwrap()], false)
                        )
                    })
                    .collect();
                out += &format!(
                    "  {}  {}\n",
                    made_day[*x].map_or(String::new(), |d| d.to_string()),
                    k.join(", ")
                );
            }
        }
        for t in &notes {
            out += t;
        }
        if !all_differences.trim_end().ends_with("\tselect") {
            out += &format!("All differences on open dates: diff/{}.tsv\n", r.name);
        }
    }

    let near = near && !rows.ok;
    doubts.retain(|q| match &q.heading {
        None => rows.ok || near,
        Some(h) => (columns.iter()).any(|c| c.heading == *h && c.say != Say::NotSure),
    });
    let dialect = s.dialect();
    let strange: Vec<usize> = (0..n).filter(|l| odd(*l)).collect();
    let as_if = |rows: &RowsResult| {
        report(
            raw, &reg, d, &columns, rows, &pairs, &made, &at, &forgotten, &keys, &made_day,
            dialect, day_col, &strange, &above, &unfilled, near, &doubts,
        )
    };
    let finding = as_if(&rows);
    // the same once a person has said yes to the rows
    let waiting = near.then(|| {
        as_if(&RowsResult {
            ok: true,
            ..rows.clone()
        })
    });
    let open_places: HashSet<&str> = (0..n)
        .filter(|l| !kept[*l])
        .flat_map(|l| raw.rows[reg.rec[l]].cells.iter().map(|c| c.at.as_str()))
        .filter(|a| !a.is_empty())
        .collect();
    let told: Vec<&Mistake> = finding
        .mistakes
        .iter()
        .filter(|x| open_places.contains(x.at.as_str()) && x.kind != MistakeKind::ExtraRow)
        .collect();
    if !told.is_empty() {
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        told.iter()
            .for_each(|x| *kinds.entry(format!("{:?}", x.kind)).or_default() += 1);
        let mut kinds: Vec<(String, usize)> = kinds.into_iter().collect();
        kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
        let kinds: Vec<String> = kinds.iter().map(|k| format!("{} {}", k.0, k.1)).collect();
        out += &format!(
            "Likely mistakes in the old workbook, open dates: {} ({}). Do not bend the SELECT to fit them.\n",
            told.len(),
            kinds.join(", ")
        );
        for x in told.iter().take(examples) {
            let am = m.factor.is_some()
                && reg
                    .f
                    .iter()
                    .any(|f| f.heading == x.heading && amounts(&f.y));
            out += &format!(
                "  {} {}: {:?}, workbook {}, database {}\n",
                x.at,
                x.heading,
                x.kind,
                quote(&m.value(&x.in_book, am)),
                quote(&m.value(&x.expected, am))
            );
        }
    }
    let asked = d.rows_ask.as_ref().filter(|_| near);
    let done = (rows.ok || asked.is_some()) && columns.iter().all(|c| c.say != Say::NotSure);
    if done {
        let waits = columns.iter().filter(|c| c.say == Say::Waits);
        let marked: Vec<&str> = (columns
            .iter()
            .filter(|c| c.doubt.is_some() && c.say == Say::Accepted))
        .map(|c| c.heading.as_str())
        .chain(rows.doubt.as_ref().map(|_| "the rows"))
        .collect();
        let waits: Vec<&str> = waits.map(|c| c.heading.as_str()).collect();
        out += "This report is settled";
        if !waits.is_empty() {
            out += &format!(
                ", but the app leaves {} to people until an administrator has answered",
                waits.join(" | ")
            );
        }
        if !marked.is_empty() {
            out += &format!(
                ", but a question is left for a few codes ({}): the app marks their lines until an administrator has answered",
                marked.join(" | ")
            );
        }
        out += ".\n";
    }
    let mut sheets = BTreeMap::new();
    if let Some((f, x)) = field(SHEET)
        .and_then(|f| Some((f, at[f]?)))
        .filter(|_| r.sheets)
    {
        for (l, q) in &pairs {
            sheets
                .entry(show(&reg.f[f].y[*l]))
                .or_insert_with(|| show(&made.rows[*q][x]));
        }
    }
    Ok(Proof {
        sheets,
        differences: all_differences,
        rows,
        columns,
        finding,
        doubts,
        waiting,
        text: out,
        done,
    })
}

fn these(n: usize) -> String {
    match n {
        1 => "one".into(),
        n => format!("these {n}"),
    }
}
/// The values as they may be shown, and all of them. `of`: a value, and whether an open date has it.
fn names_of(
    f: &whose::Few,
    of: &dyn Fn(&Key) -> (Value, bool),
    more: &dyn Fn(&Key) -> String,
    m: &mut Mask,
) -> (String, Vec<Value>) {
    let all: Vec<(Value, bool)> = f.values.iter().map(|v| of(&v.key)).collect();
    let mut out: Vec<String> = (all.iter().zip(&f.values))
        .filter(|v| v.0 .1)
        .take(8)
        .map(|(v, k)| m.value(&v.0, false) + &more(&k.key))
        .collect();
    let rest = all.len() - out.len();
    if rest > 0 {
        out.push(match all.iter().filter(|v| !v.1).count() {
            n if n == rest => format!("{n} that only the dates kept aside have"),
            _ => format!("{rest} more"),
        });
    }
    (out.join(", "), all.into_iter().map(|v| v.0).collect())
}
/// Misses that belong to a few codes from some day on: the column is judged by the other lines, and what is
/// left is a question.
#[allow(clippy::too_many_arguments)]
fn codes_apart(
    c: &mut ColumnResult,
    reg: &Reg,
    i: usize,
    once: &[Pair],
    seen: &[Seen],
    (made, made_day, at, keys, cut): (
        &Made,
        &[Option<NaiveDate>],
        &[Option<usize>],
        &[usize],
        Option<NaiveDate>,
    ),
    tied: &dyn Fn(&[usize]) -> bool,
    // codes whose lines are missing or too many
    rows: Option<&whose::Few>,
    doubts: &mut Vec<Doubt>,
    m: &mut Mask,
) {
    // also where neither has anything: those are right, and without them a code that is nearly always empty
    // would seem wrong whenever it is not
    let there: Vec<usize> = (0..seen.len()).collect();
    let bad: Vec<bool> = there.iter().map(|k| !seen[*k].ok).collect();
    // the database's word, where it has one: a line still "open" in the workbook has more wrong than that
    let of_line = |j: usize, k: usize| match at[j] {
        Some(x) => key(&made.rows[once[k].1][x]),
        None => reg.f[j].keys[once[k].0],
    };
    let short = |f: &Fld| f.is != Is::Date && !f.derived && f.dec == 0;
    if bad.iter().filter(|b| **b).count() < 2 || there.len() > 300_000 {
        return;
    }
    let groups: Vec<whose::Group> = (reg.f.iter().enumerate())
        .filter(|(j, f)| *j != i && short(f) && f.distinct >= 3)
        .map(|(j, _)| whose::Group {
            field: j,
            key: keys.contains(&j),
            of: there.iter().map(|k| of_line(j, *k)).collect(),
        })
        .collect();
    let day: Vec<_> = (there.iter())
        .map(|k| made_day[once[*k].1].or(reg.d[once[*k].0]))
        .collect();
    // one question instead of many: are the misses with the lines that are wrong anyway?
    let with_rows = || {
        let f = rows?;
        let (mut mine, mut others) = ((0, 0), (0, 0));
        for (j, b) in there.iter().zip(&bad) {
            let late = day[mine.1 + others.1].is_some_and(|d| d >= f.from());
            let t = match late && f.has(&of_line(f.field, *j)) {
                true => &mut mine,
                false => &mut others,
            };
            *t = (t.0 + *b as usize, t.1 + 1);
        }
        let p = (others.0 as f64 + 1.0) / (others.1 as f64 + 2.0);
        (mine.0 >= 2 && whose::tail(mine.0, mine.1, p) < 1e-3).then(|| f.clone())
    };
    let Some(f) = whose::whose(&groups, &bad, &day, cut).or_else(with_rows) else {
        return;
    };
    if f.papers || !f.values.iter().any(|v| v.still) {
        return;
    }
    let from = f.from();
    let g = &reg.f[f.field];
    let is = |k: usize| {
        let d = made_day[once[k].1].or(reg.d[once[k].0]);
        f.has(&of_line(f.field, k)) && d.is_none_or(|d| d >= from)
    };
    if c.say != Say::Accepted {
        // would the others be accepted?
        let mut o = c.clone();
        (o.open, o.kept, o.say, o.why) = Default::default();
        let mut rest = vec![];
        for (_, s) in seen.iter().enumerate().filter(|x| !is(x.0)) {
            if s.kept { &mut o.kept } else { &mut o.open }.add(s.ok);
            rest.push(*s);
        }
        let how = look(&reg.f[i], &rest, tied);
        o.explained = how.explained;
        judge(&mut o, false, false, how);
        accept::guard(&mut o);
        if o.say != Say::Accepted || o.kept.all * 2 < c.kept.all {
            return;
        }
        c.say = Say::Waits;
    }
    let of = |k: &Key| {
        let mut on = (0..once.len()).filter(|l| of_line(f.field, *l) == *k);
        let one = on.clone().next().map(|l| match at[f.field] {
            Some(x) => made.rows[once[l].1][x].clone(),
            None => g.y[once[l].0].clone(),
        });
        (one.unwrap_or_default(), on.any(|l| !seen[l].kept))
    };
    let (names, values) = names_of(&f, &of, &|_| String::new(), m);
    let t = |names: &str| {
        format!("for {} {}{names} the workbook differs from {from} on: a new rule, or another code for the same? Ask the client", these(f.values.len()), g.heading)
    };
    c.why = format!("right on the other lines; {}", t(&format!(" ({names})")));
    c.doubt = Some(t(&format!(" ({names})")));
    doubts.push(Doubt {
        heading: Some(reg.f[i].heading.clone()),
        by: g.heading.clone(),
        values,
        from: Some(from),
        text: t(""),
    });
}

/// From which date on lines are kept aside, when they are looked at by another date than the one they were
/// chosen by: the date that parts them best.
fn new_cut(d: &[Option<NaiveDate>], kept: &[bool]) -> Option<NaiveDate> {
    let mut v: Vec<(NaiveDate, bool)> = (d.iter().zip(kept))
        .filter_map(|(d, k)| Some(((*d)?, *k)))
        .collect();
    v.sort_unstable();
    let mut right = v.iter().filter(|x| x.1).count();
    let mut best = (right, v.first()?.0);
    for (i, x) in v.iter().enumerate() {
        // `right`: with the cut at this line's date
        if i > 0 && v[i - 1].0 != x.0 && right > best.0 {
            best = (right, x.0);
        }
        right = if x.1 { right - 1 } else { right + 1 };
    }
    Some(best.1)
}
/// The index of values, read when it is first asked for.
struct Index<'a>(
    std::cell::OnceCell<Option<Values>>,
    &'a dyn Fn() -> Option<Values>,
);
impl Index<'_> {
    fn get(&self) -> Option<&Values> {
        self.0.get_or_init(|| (self.1)()).as_ref()
    }
}
/// Rows of the SELECT in two parts, to look for what sets them apart.
fn of_rows<'a>(
    made: &'a Made,
    day: &[Option<NaiveDate>],
    at: &[Option<usize>],
    keys: &[usize],
    bad: &[usize],
    good: &[usize],
    dates: (NaiveDate, NaiveDate),
) -> Items<'a> {
    let all = Items::few(bad, good);
    let row = |x: &(bool, usize)| &made.rows[x.1];
    Items {
        bad: all.iter().map(|x| x.0).collect(),
        names: made.names.clone(),
        cells: all.iter().map(|x| row(x).iter().collect()).collect(),
        keys: all
            .iter()
            .map(|x| keys.iter().map(|k| &row(x)[at[*k].unwrap()]).collect())
            .collect(),
        day: all.iter().map(|x| day[x.1]).collect(),
        from: dates.0,
        to: dates.1,
    }
}
/// Lines of the workbook in two parts.
fn of_lines<'a>(
    reg: &'a Reg,
    keys: &[usize],
    bad: &[usize],
    good: &[usize],
    dates: (NaiveDate, NaiveDate),
) -> Items<'a> {
    let all = Items::few(bad, good);
    Items {
        bad: all.iter().map(|x| x.0).collect(),
        names: vec![],
        cells: vec![vec![]; all.len()],
        keys: all
            .iter()
            .map(|x| keys.iter().map(|k| &reg.f[*k].y[x.1]).collect())
            .collect(),
        day: all.iter().map(|x| reg.d[x.1]).collect(),
        from: dates.0,
        to: dates.1,
    }
}
/// For the months before and after, does the column give the first of the row's own month?
fn month_moves(
    s: &mut dyn source::Source,
    sql: &str,
    dates: (NaiveDate, NaiveDate),
    day: usize,
    x: usize,
) -> bool {
    let Some(first) = dates.0.with_day(1) else {
        return false;
    };
    let parts = [
        (first - Months::new(2), first - Days::new(1)),
        (
            first + Months::new(1),
            first + Months::new(3) - Days::new(1),
        ),
    ];
    let mut n = 0;
    for (a, z) in parts {
        let Ok(made) = run(s, sql, a, z) else {
            return false;
        };
        for r in &made.rows {
            let own = as_day(&r[day]).and_then(|d| d.with_day(1));
            if own.is_none() || as_day(&r[x]) != own {
                return false;
            }
            n += 1;
        }
    }
    n > 0
}
/// The days on which a rule can have changed: after the last line of the old one, `a`, up to the first line of
/// the new one, `z`.
fn began(a: NaiveDate, z: NaiveDate) -> String {
    let first = a.succ_opt().unwrap_or(z).min(z);
    let mut out = format!("The first day it can have begun is {first}");
    if first < z {
        out += &format!(" (no line tells between that day and {z}): write {first} in the CASE");
        let start = std::iter::successors(Some(first), |d| d.succ_opt())
            .take_while(|d| *d <= z)
            .find(|d| d.day() == 1);
        if let Some(d) = start.filter(|d| *d != first) {
            out += &format!(
                ", or {d}, the first of a month, if that is likelier, and tell the client"
            );
        }
    }
    out
}
/// A stretch of days that holds nearly all misses and little else, with right lines after it.
fn spell(all: &[(NaiveDate, bool)]) -> Option<(NaiveDate, NaiveDate)> {
    let mut days: BTreeMap<NaiveDate, (f64, f64)> = BTreeMap::new();
    for (d, ok) in all {
        let e = days.entry(*d).or_default();
        if *ok {
            e.1 += 1.0
        } else {
            e.0 += 1.0
        }
    }
    let bad: f64 = days.values().map(|x| x.0).sum();
    let good: f64 = days.values().map(|x| x.1).sum();
    if bad < 4.0 || good < 10.0 {
        return None;
    }
    let d: Vec<(NaiveDate, f64, f64)> = days.iter().map(|(d, x)| (*d, x.0, x.1)).collect();
    let (mut best, mut now) = ((0.0, 0, 0), (0.0, 0));
    for (i, x) in d.iter().enumerate() {
        if now.0 <= 0.0 {
            now = (0.0, i);
        }
        now.0 += x.1 / bad - x.2 / good;
        if now.0 > best.0 {
            best = (now.0, now.1, i);
        }
    }
    let v = &d[best.1..=best.2];
    let (b, g): (f64, f64) = (v.iter().map(|x| x.1).sum(), v.iter().map(|x| x.2).sum());
    let after: f64 = d[best.2 + 1..].iter().map(|x| x.2).sum();
    let clear = b >= 0.85 * bad && b >= g && g <= 0.2 * good && v.len() > 1;
    let before = best.1.checked_sub(1).and_then(|i| d[i].0.succ_opt());
    (clear && after >= 5.0).then(|| (before.unwrap_or(v[0].0), v[v.len() - 1].0))
}
fn judge(c: &mut ColumnResult, first: bool, single: bool, how: Look) {
    // what is no slip counts in full, and the slips must not be more than a book has
    let rest = Tally {
        right: c.kept.right + how.explained,
        all: c.kept.all,
    };
    let misses = c.kept.all - c.kept.right;
    let few = how.explained > 0
        && (misses - how.explained) * 3 <= misses
        && c.open.holds(0.95)
        && rest.holds(0.95)
        && accept::by_chance(misses, c.kept.all);
    let forgiven = few
        || c.kept.all >= 20
            && c.kept.rate() >= 0.9
            && c.open.holds(0.95)
            && (how.all && how.slips || how.slips && c.open.all >= 100 && c.open.rate() >= 0.98);
    let (o, k) = (c.open, c.kept);
    c.why = if o.all + k.all == 0 {
        "no lines to compare".into()
    } else if single {
        "the SELECT names single lines".into()
    } else if k.all < 3 {
        "too few lines on the dates kept aside".into()
    } else if first {
        if o.rate() >= 0.97 && k.holds(0.97) {
            c.say = Say::Accepted;
            "hardly ever changed: \"sql\" fits too".into()
        } else if o.rate() >= 0.8 && k.rate() >= 0.75 && c.beyond >= 0.75 {
            c.say = Say::Accepted;
            "ask the client whether people start from this value".into()
        } else {
            "too often something else: typed".into()
        }
    } else if c.beyond < 0.5 {
        if o.rate() > 0.95 {
            "nearly always the same value: constant or blank?"
        } else {
            "no better than shuffled lines"
        }
        .into()
    } else if how.step {
        "the differences are the same step again and again: another rule is nearer".into()
    } else if how.run {
        "lines in a row are wrong on the dates kept aside: a rule that changed".into()
    } else if !k.holds(0.95) && !forgiven {
        let those = if how.slips {
            "; the misses there look like typing slips, but they are many"
        } else {
            "; the misses there do not look like typing slips"
        };
        if o.holds(0.95) {
            format!("fits the open dates, fails on the {} lines kept aside: a rule that changed, or a wrong one{those}", k.all)
        } else {
            format!("not right often enough{those}")
        }
    } else if c.beyond < 0.8 {
        "little better than shuffled lines".into()
    } else if o.rate() < 0.85 {
        if k.rate() >= 0.97 && k.all >= 20 {
            c.say = Say::Accepted;
            "older dates follow another rule".into()
        } else {
            "not right often enough on the open dates".into()
        }
    } else {
        c.say = Say::Accepted;
        if k.holds(0.95) {
            String::new()
        } else {
            "the misses on the dates kept aside look like typing slips".into()
        }
    };
}
fn accept_plain(c: &mut ColumnResult, no: &str) {
    if c.open.holds(0.93) && (c.kept.all == 0 || c.kept.holds(0.93)) {
        c.say = Say::Accepted;
    } else {
        c.why = no.into();
    }
}

/// A column that is nearly always one value: what of the other values?
enum Changes {
    /// The SELECT gives every one of them, this many.
    Told(usize),
    /// The SELECT never leaves the one value either, and the few others are slips.
    Never,
    Other,
}
fn changes(f: &Fld, seen: &[Seen]) -> Changes {
    let mut n: HashMap<Key, usize> = HashMap::new();
    seen.iter()
        .for_each(|s| *n.entry(key(s.book)).or_default() += 1);
    let Some((usual, _)) = n.into_iter().max_by_key(|x| x.1) else {
        return Changes::Other;
    };
    let is = |v: &Value| {
        key(v) == usual
            || f.dec > 0 && number(v).map(|x| key(&Value::Num(round(x, f.dec)))) == Some(usual)
    };
    let others = seen.iter().filter(|s| !is(s.book)).count();
    let told = seen.iter().filter(|s| !is(s.book) && s.ok).count();
    let away = seen.iter().filter(|s| !is(s.made) && !s.ok).count();
    let gives = seen.iter().filter(|s| !is(s.made)).count();
    if others >= 2 && told == others && away * 4 <= told {
        Changes::Told(told)
    } else if gives == 0 && others * 20 <= seen.len() {
        Changes::Never
    } else {
        Changes::Other
    }
}
/// Agreement beyond that of shuffled lines, worked out exactly from how often each value occurs.
fn beyond(f: &Fld, pairs: &[Pair], made: &Made, x: usize, right: f64) -> f64 {
    let n = pairs.len() as f64;
    if n == 0.0 {
        return 0.0;
    }
    let k = |v: &Value| match number(v) {
        Some(q) => key(&Value::Num(round(q, f.dec))),
        None => key(v),
    };
    let mut a: HashMap<Key, f64> = HashMap::new();
    let mut b: HashMap<Key, f64> = HashMap::new();
    for (l, q) in pairs {
        *a.entry(k(&f.y[*l])).or_default() += 1.0 / n;
        *b.entry(k(&made.rows[*q][x])).or_default() += 1.0 / n;
    }
    let p: f64 = a.iter().map(|(k, p)| p * b.get(k).unwrap_or(&0.0)).sum();
    if p > 0.999 {
        return 0.0;
    }
    ((right / n - p) / (1.0 - p)).clamp(-1.0, 1.0)
}

/// Puts lines and rows together: by the key, then what is left by everything else they share.
/// Returns also how many lines have a key that another line has.
fn pair(
    reg: &Reg,
    lines: &[usize],
    made: &Made,
    made_day: &[Option<NaiveDate>],
    keys: &[usize],
    cols: &[usize],
    at: &[Option<usize>],
) -> (Vec<Pair>, usize) {
    let k_line = |l: usize| -> Vec<Key> { keys.iter().map(|k| reg.f[*k].keys[l]).collect() };
    let k_row = |x: usize| -> Vec<Key> {
        keys.iter()
            .map(|k| {
                let v = &made.rows[x][at[*k].unwrap()];
                if reg.f[*k].is == Is::Date {
                    as_day(v).map_or(key(v), |d| key(&Value::Date(d)))
                } else {
                    key(v)
                }
            })
            .collect()
    };
    let likeness = |l: usize, x: usize| -> f32 {
        let (mut a, mut b) = (0.0, 0.0);
        for c in cols {
            let f = &reg.f[*c];
            b += f.bits[l];
            if same(f, &f.y[l], &made.rows[x][at[*c].unwrap()]) {
                a += f.bits[l];
            }
        }
        if reg.d[l].is_some() && reg.d[l] == made_day[x] {
            a += 1.0;
        }
        a / (b + 1.0)
    };
    let mut by: HashMap<Vec<Key>, Vec<usize>> = HashMap::new();
    (0..made.rows.len()).for_each(|x| by.entry(k_row(x)).or_default().push(x));
    let mut group: BTreeMap<Vec<Key>, Vec<usize>> = BTreeMap::new();
    lines
        .iter()
        .for_each(|l| group.entry(k_line(*l)).or_default().push(*l));
    let twice = group
        .values()
        .filter(|g| g.len() > 1)
        .map(|g| g.len() - 1)
        .sum();
    let mut out: Vec<Pair> = vec![];
    let mut used = vec![false; made.rows.len()];
    let mut left: Vec<usize> = vec![];
    // best first within a group of candidates
    let greedy = |ls: &[usize],
                  xs: &[usize],
                  least: f32,
                  used: &mut Vec<bool>,
                  left: &mut Vec<usize>,
                  out: &mut Vec<Pair>| {
        let mut all: Vec<(f32, usize, usize)> = ls
            .iter()
            .flat_map(|l| xs.iter().map(move |x| (*l, *x)))
            .map(|(l, x)| (likeness(l, x), l, x))
            .filter(|c| c.0 >= least)
            .collect();
        all.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut done: HashSet<usize> = HashSet::new();
        for (_, l, x) in all {
            if !used[x] && !done.contains(&l) {
                used[x] = true;
                done.insert(l);
                out.push((l, x));
            }
        }
        left.extend(ls.iter().filter(|l| !done.contains(l)));
    };
    for (k, ls) in &group {
        match by.get(k) {
            Some(xs) if ls.len() * xs.len() <= 250_000 => {
                greedy(ls, xs, 0.0, &mut used, &mut left, &mut out)
            }
            _ => left.extend(ls),
        }
    }
    // two mistyped keys can point at each other's rows: let go of pairs that share far less than the rest
    if cols.len() > keys.len() + 2 {
        let mut like: Vec<f32> = out.iter().map(|p| likeness(p.0, p.1)).collect();
        like.sort_by(f32::total_cmp);
        let usual = like.get(like.len() / 2).copied().unwrap_or(0.0);
        out.retain(|p| {
            let ok = likeness(p.0, p.1) >= usual * 0.4;
            if !ok {
                used[p.1] = false;
                left.push(p.0);
            }
            ok
        });
    }
    // a mistyped key: the other columns say which row it is
    let free: Vec<usize> = (0..made.rows.len()).filter(|x| !used[*x]).collect();
    let rest = std::mem::take(&mut left);
    if cols.len() > keys.len() + 1 && free.len().saturating_mul(rest.len()) <= 4_000_000 {
        greedy(&rest, &free, 0.6, &mut used, &mut left, &mut out);
    } else {
        left = rest;
    }
    // what no other row fits better goes by its key after all
    for l in std::mem::take(&mut left) {
        let xs: Vec<usize> = by.get(&k_line(l)).map_or(vec![], |x| {
            x.iter().copied().filter(|x| !used[*x]).collect()
        });
        greedy(&[l], &xs, 0.0, &mut used, &mut left, &mut out);
    }
    out.sort();
    (out, twice)
}

fn place(reg: &Reg, l: usize) -> String {
    (0..reg.f.len())
        .map(|f| reg.at(f, l))
        .find(|a| !a.is_empty())
        .unwrap_or("")
        .to_string()
}
fn quote(s: &str) -> String {
    if s.is_empty() {
        "(empty)".into()
    } else {
        // whole: two long texts may differ at their very end
        format!("\"{}\"", s.replace(['\t', '\n', '\r'], " "))
    }
}
fn tell_line(reg: &Reg, l: usize, keys: &[usize], m: &mut Mask) -> String {
    let mut p: Vec<String> = reg.d[l].iter().map(|d| d.to_string()).collect();
    for k in keys.iter().filter(|k| Some(**k) != reg.day) {
        p.push(format!(
            "{}={}",
            reg.f[*k].heading,
            m.value(&reg.f[*k].y[l], false)
        ));
    }
    p.join(", ")
}
/// What the wrong lines have in common that the others have not: a date, or a value of another column.
fn common(
    reg: &Reg,
    bad: &[usize],
    all: &[usize],
    own: usize,
    m: &mut Mask,
    settled: bool,
) -> String {
    if bad.len() < 4 || bad.len() * 10 > all.len() * 9 {
        return String::new();
    }
    let is: HashSet<usize> = bad.iter().copied().collect();
    let good = all.len() - bad.len();
    let tests = reg.f.iter().map(|f| 1 + f.distinct.min(60)).sum::<usize>();
    // could it be chance? Asked more sternly of a column that is right
    let sure = |b: f64, g: f64, tests: usize| {
        let hits = (b * bad.len() as f64).round() as usize;
        let p = crate::ties::chance(hits, bad.len(), (g * good as f64) as usize, good, tests);
        p < if settled { 1e-4 } else { 0.05 }
    };
    // the share of the wrong ones it covers, and of the right ones
    let fits = |test: &dyn Fn(usize) -> bool| {
        let (mut b, mut g) = (0, 0);
        for l in all.iter().filter(|l| test(**l)) {
            if is.contains(l) {
                b += 1
            } else {
                g += 1
            }
        }
        (b as f64 / bad.len() as f64, g as f64 / good.max(1) as f64)
    };
    let mut out = String::new();
    let mut d: Vec<NaiveDate> = bad.iter().filter_map(|l| reg.d[*l]).collect();
    d.sort();
    if d.len() * 10 >= bad.len() * 9 {
        let (lo, hi) = (d[d.len() / 20], d[d.len() - 1 - d.len() / 20]);
        let (b, g) = fits(&|l| reg.d[l].is_some_and(|x| x <= hi));
        if b >= 0.9 && g <= 0.35 && bad.len() as f64 * b >= g * good as f64 && sure(b, g, 20) {
            let right = all.iter().filter(|l| !is.contains(l));
            let next = right.filter_map(|l| reg.d[*l]).filter(|x| *x > hi).min();
            if let Some(z) = next {
                out += &format!(
                    "  -> only up to {hi}: did the rule change then? {}\n",
                    began(hi, z)
                );
            }
        }
        let (b, g) = fits(&|l| reg.d[l].is_some_and(|x| x >= lo));
        if b >= 0.9 && g <= 0.35 && bad.len() as f64 * b >= g * good as f64 && sure(b, g, 20) {
            let right = all.iter().filter(|l| !is.contains(l));
            let last = right.filter_map(|l| reg.d[*l]).filter(|x| *x < lo).max();
            if let Some(a) = last {
                out += &format!(
                    "  -> only from {lo} on: did the rule change? {}\n",
                    began(a, lo)
                );
            }
        }
    }
    let mut told = 0;
    for (i, f) in reg.f.iter().enumerate() {
        if i == own || f.distinct > 60 || f.distinct < 2 || Some(i) == reg.day {
            continue;
        }
        let mut c: HashMap<Key, (usize, usize)> = HashMap::new();
        bad.iter().for_each(|l| {
            let e = c.entry(f.keys[*l]).or_insert((0, *l));
            e.0 += 1;
        });
        let Some((k, (n, l))) = c.into_iter().max_by_key(|x| x.1 .0) else {
            continue;
        };
        if n * 10 < bad.len() * 9 {
            continue;
        }
        let (_, g) = fits(&|l| f.keys[l] == k);
        if g <= 0.3 && told < 2 && sure(n as f64 / bad.len() as f64, g, tests) {
            told += 1;
            out += &format!(
                "  -> nearly all have {} = {}\n",
                f.heading,
                quote(&m.value(&f.y[l], false))
            );
        }
    }
    out
}

/// Examples and a guess at what is behind them.
#[allow(clippy::too_many_arguments)]
fn differences(
    reg: &Reg,
    i: usize,
    pairs: &[Pair],
    bad: &[Pair],
    made: &Made,
    x: usize,
    kept: &[bool],
    keys: &[usize],
    m: &mut Mask,
    examples: usize,
    settled: bool,
) -> String {
    let f = &reg.f[i];
    let am = m.factor.is_some() && (amounts(&f.y) || amounts(made.rows.iter().map(|r| &r[x])));
    let mut out = format!("{}: {} differences on open dates\n", f.heading, bad.len());
    let step = (bad.len() / examples.max(1)).max(1);
    for (l, q) in bad.iter().step_by(step).take(examples) {
        out += &format!(
            "  {}  {}: workbook {}, SELECT {}\n",
            reg.at(i, *l),
            tell_line(reg, *l, keys, m),
            quote(&m.value(&f.y[*l], am)),
            quote(&m.value(&made.rows[*q][x], am))
        );
    }
    let n = bad.len();
    // a settled column has only slips, unless they are very much alike
    let most = |k: usize| k * 10 >= n * 7 && k >= if settled { 8 } else { 3 };
    let v: Vec<(&Value, &Value)> = bad
        .iter()
        .map(|(l, q)| (&f.y[*l], &made.rows[*q][x]))
        .collect();
    let count = |t: &dyn Fn(&Value, &Value) -> bool| v.iter().filter(|(y, s)| t(y, s)).count();
    let empty = count(&|y, s| y.is_blank() && !s.is_blank());
    let zero = count(&|y, s| y.is_blank() && number(s) == Some(0.0));
    let nothing = count(&|y, s| s.is_blank() && !y.is_blank());
    let few = if settled { 9 * n / 10 } else { 0 };
    if zero > 2 && zero * 2 > n && zero > few {
        out += &format!("  -> {zero} times the workbook is empty where the SELECT gives 0\n");
    } else if empty > 2 && empty * 4 > n && empty > few {
        out += &format!("  -> {empty} times the workbook is empty and the SELECT is not\n");
    }
    if nothing > 2 && nothing * 4 > n && nothing > few {
        out += &format!("  -> {nothing} times the SELECT gives nothing\n");
    }
    // the same step or factor every time
    let mut steps: HashMap<String, usize> = HashMap::new();
    for (y, s) in &v {
        if let (Some(a), Some(b)) = (y.as_date(), as_day(s)) {
            *steps
                .entry(format!("the workbook is {} days later", (a - b).num_days()))
                .or_default() += 1;
        } else if let (Some(a), Some(b)) = (number(y), number(s)) {
            if b != 0.0 && a != 0.0 {
                let q = round(a / b, 3);
                if q != 1.0 {
                    *steps
                        .entry(format!("workbook = SELECT x {}", show(&Value::Num(q))))
                        .or_default() += 1;
                }
            }
            if !am && decimals(a - b) <= f.dec.max(2) {
                *steps
                    .entry(format!(
                        "workbook = SELECT {:+}",
                        round(a - b, f.dec.max(2))
                    ))
                    .or_default() += 1;
            }
        }
    }
    if let Some((t, k)) = steps
        .into_iter()
        .max_by(|a, b| (a.1, &b.0).cmp(&(b.1, &a.0)))
        .filter(|x| most(x.1))
    {
        out += &format!("  -> {k} times {t}\n");
    }
    // one in the last place, now more and now less or always: halves
    let unit = 0.1f64.powi(f.dec as i32);
    let one = count(&|y, s| match (number(y), number(s)) {
        (Some(a), Some(b)) => f.dec > 0 && ((round(b, f.dec) - a).abs() - unit).abs() < unit * 1e-3,
        _ => false,
    });
    if most(one) || !settled && one >= 5 {
        out += &format!("  -> {one} times only one in the last place: rounding of halves, see \"Halves\" in the skill\n");
    }
    let plain = |v: &Value| crate::bare(&show(v));
    let looks = count(&|y, s| !y.is_blank() && number(y).is_none() && plain(y) == plain(s));
    let part = count(&|y, s| {
        number(y).is_none()
            && !y.is_blank()
            && !s.is_blank()
            && plain(y) != plain(s)
            && (plain(s).contains(&plain(y)) || plain(y).contains(&plain(s)))
    });
    if most(looks) {
        out += "  -> only spaces or signs differ\n";
    } else if most(part) {
        out += "  -> one is a part of the other\n";
    }
    // lines where neither has anything say nothing
    let open: Vec<usize> = pairs
        .iter()
        .filter(|(l, q)| !kept[*l] && !(f.y[*l].is_blank() && made.rows[*q][x].is_blank()))
        .map(|p| p.0)
        .collect();
    out += &common(
        reg,
        &bad.iter().map(|p| p.0).collect::<Vec<_>>(),
        &open,
        i,
        m,
        settled,
    );
    out
}

/// The result in the words of the app.
#[allow(clippy::too_many_arguments)]
fn report(
    raw: &Region,
    reg: &Reg,
    d: &Def,
    columns: &[ColumnResult],
    rows: &RowsResult,
    pairs: &[Pair],
    made: &Made,
    at: &[Option<usize>],
    extra: &[usize],
    keys: &[usize],
    made_day: &[Option<NaiveDate>],
    dialect: source::Dialect,
    day_col: Option<usize>,
    odd: &[usize],
    above: &[HashMap<usize, usize>],
    unfilled: &[HashSet<usize>],
    near: bool,
    doubts: &[Doubt],
) -> Finding {
    let mut out = Finding {
        region: raw.id.clone(),
        score: Score {
            rows: rows.open.all + rows.kept.all,
            rows_found: rows.open.right + rows.kept.right,
            rows_extra: extra.len(),
            ..Default::default()
        },
        ..Default::default()
    };
    if rows.ok {
        out.sql = Some(WrittenSql {
            text: d.sql.clone(),
            dialect: match dialect {
                source::Dialect::Sqlite => "sqlite",
                source::Dialect::SqlServer => "sqlserver",
                source::Dialect::Postgres => "postgres",
                source::Dialect::MySql => "mysql",
            }
            .into(),
            day: day_col.map(|c| made.names[c].clone()),
            key: keys.iter().map(|k| reg.f[*k].heading.clone()).collect(),
            columns: reg
                .f
                .iter()
                .zip(at)
                .filter_map(|(f, a)| Some((f.heading.clone(), made.names[(*a)?].clone())))
                .collect(),
            rows_by_people: d.rows_by_people,
        });
    }
    for (i, c) in columns.iter().enumerate() {
        let ok = c.say == Say::Accepted;
        let note = d
            .columns
            .iter()
            .find(|x| crate::bare(&x.0) == crate::bare(&c.heading))
            .map_or(String::new(), |x| x.2.clone());
        let from_sql = || Expr::Col {
            alias: WrittenSql::ALIAS.into(),
            column: c.heading.clone(),
        };
        let score = Score {
            cells: c.open.all,
            matched: c.open.right,
            held_cells: c.kept.all,
            held_matched: c.kept.right,
            ..Default::default()
        };
        let rate = format!(
            "Right on {} of the lines, and on {} of the latest dates, which were kept aside.",
            c.open.percent(),
            c.kept.percent()
        );
        let mut sure = (c.kept.right as f64 + 1.0) / (c.kept.all as f64 + 2.0);
        if c.doubt.is_some() {
            // below what the app uses without a yes
            sure = sure.min(0.85);
        }
        let (source, confidence, explain) = match (&c.verdict, ok) {
            (Some(Verdict::Sql), true) if rows.ok => (
                Source::Rule(from_sql()),
                sure.min(c.beyond),
                format!(
                    "From the database. {rate}{}{}",
                    match above[i].is_empty() {
                        true => "",
                        false => " The workbook writes it once and leaves the lines below empty.",
                    },
                    match c.doubt.is_none()
                        && (c.kept.all < SEEN_ENOUGH || sure.min(c.beyond) < 0.9)
                    {
                        true =>
                            " That is little to go by: look at the examples before you say yes.",
                        false => "",
                    }
                ),
            ),
            (Some(Verdict::First), true) if rows.ok => (
                Source::RuleThenTyped(from_sql()),
                sure,
                format!(
                    "The database gives a first value that people change on some lines. {rate}"
                ),
            ),
            (Some(Verdict::Formula), true) => (
                Source::Formula(
                    raw.fields[i]
                        .formula
                        .as_ref()
                        .map_or(String::new(), |f| f.0.clone()),
                ),
                0.98,
                "The workbook works it out.".into(),
            ),
            (Some(Verdict::Constant(v)), true) => {
                (Source::Constant(v.clone()), 0.97, "Always the same.".into())
            }
            (Some(Verdict::Running(r)), true) => (
                Source::RunningNumber { restart: r.clone() },
                0.97,
                "A running number.".into(),
            ),
            (Some(Verdict::Blank), true) => (Source::Blank, 0.97, "Always empty.".into()),
            (Some(Verdict::Typed), _) => (
                Source::Typed {
                    why: if note.is_empty() {
                        "Nothing in the database gives it.".into()
                    } else {
                        note.clone()
                    },
                },
                0.9,
                "Typed by people.".into(),
            ),
            // never in use before somebody says yes
            (Some(Verdict::Sql), _) if rows.ok && c.say == Say::Waits => {
                let (best, why) = match &c.words {
                    Some(w) => (w.rule(from_sql()), w.tell()),
                    None => (from_sql(), {
                        let mut t = c.why.chars();
                        let first = t
                            .next()
                            .map_or(String::new(), |c| c.to_uppercase().to_string());
                        format!("{first}{}", t.as_str())
                    }),
                };
                (
                    Source::Unsure {
                        best: Some(best),
                        why: why.clone(),
                    },
                    sure.min(c.beyond).clamp(0.0, 0.85),
                    format!(
                        "Waits for your answer. {why} {}{rate}",
                        match c.words {
                            Some(_) => "Letter by letter, with the words as they were: ",
                            None => "",
                        }
                    ),
                )
            }
            (_, _) => {
                let why = match (ok, c.why.is_empty()) {
                    (true, _) if near => format!("Waits for the rows: which lines the report has is not proven, and somebody must say yes to them first. {rate}"),
                    (true, _) => "Which lines the report has is not proven.".to_string(),
                    (_, false) => format!("Not proven: {}.", c.why),
                    _ => "Not proven.".into(),
                };
                (
                    Source::Unsure {
                        best: None,
                        why: why.clone(),
                    },
                    0.0,
                    why,
                )
            }
        };
        out.fields.push(FieldFinding {
            heading: c.heading.clone(),
            source,
            confidence,
            score,
            explain: {
                let ask = doubts
                    .iter()
                    .filter(|q| q.heading.as_ref() == Some(&c.heading));
                let ask = ask.map(|q| format!(" But {}.", q.text)).collect::<String>();
                match note.is_empty() {
                    true => format!("{explain}{ask}"),
                    false => format!("{note} {explain}{ask}"),
                }
            },
        });
        if c.verdict == Some(Verdict::Sql) && ok {
            // where nobody filled the column there is nothing to put right
            let there: Vec<Pair> = pairs
                .iter()
                .filter(|p| !unfilled[i].contains(&p.0))
                .copied()
                .collect();
            let x = at[i].unwrap();
            out.mistakes
                .extend(wrong_cells(reg, i, &there, made, x, &above[i]));
        }
    }
    if rows.ok {
        wrong_rows(
            reg,
            pairs,
            made,
            at,
            extra,
            keys,
            made_day,
            d.rows_by_people,
            &mut out.mistakes,
        );
        odd_dates(reg, odd, pairs, made_day, &mut out.mistakes);
    }
    out
}
/// Dates far from those of the lines around them, where no column has said so yet.
fn odd_dates(
    reg: &Reg,
    odd: &[usize],
    pairs: &[Pair],
    made_day: &[Option<NaiveDate>],
    out: &mut Vec<Mistake>,
) {
    let Some(day) = reg.day else { return };
    for l in odd {
        let at = reg.at(day, *l);
        if at.is_empty() || out.iter().any(|m| m.at == at) {
            continue;
        }
        let right = pairs.iter().find(|p| p.0 == *l).and_then(|p| made_day[p.1]);
        if right.is_some() && right == reg.d[*l] {
            continue;
        }
        out.push(Mistake {
            at: at.to_string(),
            heading: reg.f[day].heading.clone(),
            in_book: reg.f[day].y[*l].clone(),
            expected: right.map_or(Value::Null, Value::Date),
            kind: MistakeKind::WrongDay,
            explain: match right {
                Some(d) => format!("The database says {}.", d.format("%d/%m/%Y")),
                None => "This date is far from those of the lines around it.".into(),
            },
            confidence: 0.85,
        });
    }
}
/// Per line, which cell of the column it has: the same number when lines share one cell.
fn cells(reg: &Reg, i: usize, above: &HashMap<usize, usize>) -> Vec<usize> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut next = 0;
    (0..reg.n())
        .map(|l| {
            let at = reg.at(i, *above.get(&l).unwrap_or(&l));
            if let Some(c) = seen.get(at).filter(|_| !at.is_empty()) {
                return *c;
            }
            seen.insert(at, next);
            next += 1;
            next - 1
        })
        .collect()
}
fn wrong_cells(
    reg: &Reg,
    i: usize,
    pairs: &[Pair],
    made: &Made,
    x: usize,
    above: &HashMap<usize, usize>,
) -> Vec<Mistake> {
    let f = &reg.f[i];
    let known: HashSet<Key> = pairs
        .iter()
        .filter(|(l, q)| same(f, &f.y[*l], &made.rows[*q][x]))
        .map(|p| f.keys[p.0])
        .collect();
    let at = |l: usize| reg.at(i, *above.get(&l).unwrap_or(&l));
    let mut out = vec![];
    let mut above: Option<(usize, &Value)> = None;
    let mut told = HashSet::new();
    for (l, q) in pairs {
        let v = &made.rows[*q][x];
        if !same(f, &f.y[*l], v) && told.insert((at(*l), key(v))) {
            let up = above.filter(|a| a.0 + 1 == *l).map(|a| a.1);
            let (kind, explain, confidence) =
                find::mistakes::judge(f, &f.y[*l], v, up, known.contains(&f.keys[*l]));
            out.push(Mistake {
                at: at(*l).to_string(),
                heading: f.heading.clone(),
                in_book: f.y[*l].clone(),
                expected: match number(v) {
                    Some(n) if f.is == Is::Number => Value::Num(round(n, f.dec)),
                    _ => v.clone(),
                },
                kind,
                explain,
                confidence,
            });
        }
        above = Some((*l, v));
    }
    out
}
#[allow(clippy::too_many_arguments)]
fn wrong_rows(
    reg: &Reg,
    pairs: &[Pair],
    made: &Made,
    at: &[Option<usize>],
    extra: &[usize],
    keys: &[usize],
    made_day: &[Option<NaiveDate>],
    by_people: bool,
    out: &mut Vec<Mistake>,
) {
    let k = |l: usize| keys.iter().map(|k| reg.f[*k].keys[l]).collect::<Vec<_>>();
    let there: HashMap<Vec<Key>, usize> = pairs.iter().map(|p| (k(p.0), p.0)).collect();
    let paired: HashSet<usize> = pairs.iter().map(|p| p.0).collect();
    let head = keys.iter().find(|k| Some(**k) != reg.day).or(keys.first());
    let Some(head) = head.map(|k| (*k, reg.f[*k].heading.clone())) else {
        return;
    };
    let mut push =
        |at: String, expected: Value, in_book: Value, kind, explain: String, confidence| {
            out.push(Mistake {
                at,
                heading: head.1.clone(),
                in_book,
                expected,
                kind,
                explain,
                confidence,
            })
        };
    for l in (0..reg.n()).filter(|l| !paired.contains(l)) {
        match there.get(&k(l)) {
            Some(p) => push(
                place(reg, l),
                Value::Null,
                reg.f[head.0].y[l].clone(),
                MistakeKind::DoubleRow,
                format!("The same line is already at {}.", place(reg, *p)),
                0.9,
            ),
            None => push(
                place(reg, l),
                Value::Null,
                reg.f[head.0].y[l].clone(),
                MistakeKind::ExtraRow,
                "The database has no such row for this report.".into(),
                0.7,
            ),
        }
    }
    if by_people {
        return;
    }
    for x in extra {
        let v = made.rows[*x][at[head.0].unwrap()].clone();
        let day = made_day[*x];
        let sheet = (0..reg.n())
            .filter(|l| reg.d[*l].is_some() && reg.d[*l] <= day)
            .max_by_key(|l| reg.d[*l])
            .map_or("", |l| reg.sheet(l));
        let explain = format!(
            "{} of {} is in the database but not in the workbook.",
            show(&v),
            day.map_or("?".into(), |d| d.format("%d/%m/%Y").to_string())
        );
        push(
            sheet.to_string(),
            v,
            Value::Null,
            MistakeKind::MissingRow,
            explain,
            0.8,
        );
    }
}
