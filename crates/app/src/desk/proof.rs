//! What the Proof screen shows: every column, where it comes from, how it was tested, with real examples.
use super::text;
use super::wire::{same, to_json};
use super::Engine;
use chrono::{Datelike, NaiveDate};
use model::*;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::{BTreeSet, HashMap};

/// A column needs at least this many cells on dates the finder kept aside to be called proved.
pub const ENOUGH_CELLS: usize = 20;
/// And this share of them right.
pub const ENOUGH_RIGHT: f64 = 0.98;
pub const ENOUGH_SURE: f64 = 0.9;
const EXAMPLES: usize = 6;
const EXCEPTIONS: usize = 200;

/// How far the engine's word goes. Only `Proved` is ever used without a person saying yes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// A rule that held on the dates kept aside.
    Proved,
    /// A rule that fits, but was not tested enough or not right often enough: somebody must look.
    Check,
    /// Something fits badly. Not used.
    Unsure,
    Typed,
    Formula,
    Constant,
    Running,
    Blank,
}
/// Tested enough and right often enough.
pub fn held(s: &Score) -> bool {
    s.held_cells >= ENOUGH_CELLS && s.held_matched as f64 >= ENOUGH_RIGHT * s.held_cells as f64
}
pub fn verdict(f: &FieldFinding) -> Verdict {
    match &f.source {
        Source::Rule(_) if held(&f.score) && f.confidence >= ENOUGH_SURE => Verdict::Proved,
        // People change this one on purpose, so it is right less often; being sure of it is enough.
        Source::RuleThenTyped(_)
            if f.score.held_cells >= ENOUGH_CELLS && f.confidence >= ENOUGH_SURE =>
        {
            Verdict::Proved
        }
        Source::Rule(_) | Source::RuleThenTyped(_) => Verdict::Check,
        Source::Unsure { .. } => Verdict::Unsure,
        Source::Typed { .. } => Verdict::Typed,
        Source::Formula(_) => Verdict::Formula,
        Source::Constant(_) => Verdict::Constant,
        Source::RunningNumber { .. } => Verdict::Running,
        Source::Blank => Verdict::Blank,
    }
}
/// The rule that decides which rows exist.
/// Why a rule for the rows that fits may still be chance: it draws a line through an amount ("balance over
/// 184,000"), which can part today's names from the others without being what people go by.
pub fn doubt(f: &Finding) -> Option<String> {
    fn amount(e: &Expr) -> Option<f64> {
        match e {
            Expr::Const(v @ (Value::Int(_) | Value::Num(_))) => {
                v.as_f64().filter(|x| x.abs() > 1.0)
            }
            _ => None,
        }
    }
    fn line(p: &Pred) -> Option<f64> {
        match p {
            Pred::All(v) | Pred::Any(v) => v.iter().find_map(line),
            Pred::Not(p) => line(p),
            Pred::Cmp { left, op, right } if !matches!(op, Op::Eq | Op::Ne) => {
                amount(left).or(amount(right))
            }
            _ => None,
        }
    }
    let at = f.rowset.as_ref().and_then(|r| line(&r.filter))?;
    Some(format!(
        "The limit of {} fits the old files, but it may be chance. If people do not go by it, correct the condition.",
        crate::desk::plain::number(at)
    ))
}
pub fn rows_verdict(f: &Finding) -> Verdict {
    let s = &f.score;
    if let Some(w) = &f.sql {
        // `prove` accepted the rows; the counts are from this database.
        let enough = s.rows >= ENOUGH_CELLS && s.rows_found as f64 >= 0.85 * s.rows as f64;
        return match (w.rows_by_people, enough) {
            (true, _) => Verdict::Typed,
            (_, true) => Verdict::Proved,
            _ => Verdict::Check,
        };
    }
    match f.rowset {
        None => Verdict::Typed,
        Some(_) if doubt(f).is_some() => Verdict::Check,
        Some(_)
            if s.rows >= ENOUGH_CELLS
                && s.rows_found as f64 >= ENOUGH_RIGHT * s.rows as f64
                && s.rows_extra as f64 <= (1.0 - ENOUGH_RIGHT) * s.rows as f64 =>
        {
            Verdict::Proved
        }
        Some(_) => Verdict::Check,
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Shown {
    /// `Sheet!C14`
    pub at: String,
    pub day: Option<NaiveDate>,
    /// What tells the row apart for a person: the first filled columns.
    pub row: String,
    pub book: Json,
    pub db: Json,
}
/// What a column looks like in the old files, whatever its source.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Habit {
    pub kind: Kind,
    /// Share of rows where it is filled.
    pub filled: f64,
    /// Words that come back often, commonest first.
    pub usual: Vec<String>,
    pub samples: Vec<Shown>,
    /// Codes of digits, all this long, that can begin with zeros: `0042`.
    #[serde(default)]
    pub code: Option<usize>,
    /// How often a row stands above one with a higher value on the same date; 0 when the list is not kept in
    /// this order.
    #[serde(default)]
    pub rising: usize,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Checked {
    pub cells: usize,
    pub matched: usize,
    pub examples: Vec<Shown>,
    pub exceptions: Vec<Shown>,
}
/// Rows of the workbook and rows of the rule, side by side.
#[derive(Clone, Debug, Default)]
pub struct Aligned {
    /// (record, made row)
    pub pairs: Vec<(usize, usize)>,
    pub only_in_book: Vec<usize>,
    pub only_in_db: Vec<usize>,
}

pub fn habits(region: &Region) -> Vec<Habit> {
    let days = record_days(region, None);
    (0..region.fields.len())
        .map(|c| {
            let mut n = 0usize;
            let (mut nums, mut ints, mut dates, mut times, mut bools) = (0, 0, 0, 0, 0);
            let mut words: HashMap<&str, usize> = HashMap::new();
            for r in &region.rows {
                let Some(cell) = r.cells.get(c) else { continue };
                if cell.value.is_blank() {
                    continue;
                }
                n += 1;
                match &cell.value {
                    Value::Num(_) => nums += 1,
                    Value::Int(_) => ints += 1,
                    Value::Date(_) => dates += 1,
                    Value::DateTime(_) => times += 1,
                    Value::Bool(_) => bools += 1,
                    Value::Text(t) => *words.entry(t.trim()).or_default() += 1,
                    Value::Null => {}
                }
            }
            // A few odd cells do not change what the column is.
            let most = |k: usize| n > 0 && k as f64 >= 0.9 * n as f64;
            let kind = if most(ints) {
                Kind::Int
            } else if most(ints + nums) {
                Kind::Num
            } else if most(dates) {
                Kind::Date
            } else if most(dates + times) {
                Kind::DateTime
            } else if most(bools) {
                Kind::Bool
            } else {
                Kind::Text
            };
            let code = code_width(&words, n);
            let mut usual: Vec<_> = words.into_iter().filter(|w| w.1 >= 3).collect();
            usual.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
            let samples = (0..region.rows.len())
                .rev()
                .filter(|i| {
                    region.rows[*i]
                        .cells
                        .get(c)
                        .is_some_and(|x| !x.value.is_blank())
                })
                .take(EXAMPLES)
                .map(|i| shown(region, i, c, &days, None))
                .collect();
            Habit {
                kind,
                filled: n as f64 / region.rows.len().max(1) as f64,
                usual: usual.into_iter().take(40).map(|w| w.0.into()).collect(),
                samples,
                code,
                rising: rising(region, c, &days),
            }
        })
        .collect()
}
fn rising(region: &Region, c: usize, days: &[Option<NaiveDate>]) -> usize {
    let cell = |i: usize| {
        let v = &region.rows[i].cells.get(c)?.value;
        (!v.is_blank()).then_some(v)
    };
    let (mut up, mut down) = (0, 0);
    for i in 1..region.rows.len() {
        if let (true, Some(a), Some(b)) = (days[i] == days[i - 1], cell(i - 1), cell(i)) {
            match find::cell::cmp(a, b) {
                std::cmp::Ordering::Less => up += 1,
                std::cmp::Ordering::Greater => down += 1,
                std::cmp::Ordering::Equal => {}
            }
        }
    }
    match up >= 20 && up >= 19 * down {
        true => up,
        false => 0,
    }
}
fn code_width(words: &HashMap<&str, usize>, filled: usize) -> Option<usize> {
    let mut widths: HashMap<usize, (usize, bool)> = HashMap::new();
    for (w, n) in words {
        if !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit()) {
            let x = widths.entry(w.len()).or_default();
            x.0 += n;
            x.1 |= w.len() > 1 && w.starts_with('0');
        }
    }
    // A slip or two has another length. Zeros in codes of many lengths have no rule to add them by.
    let (width, (n, zeros)) = widths.into_iter().max_by_key(|w| w.1 .0)?;
    (zeros && n * 100 >= filled * 95).then_some(width)
}
/// The dates people have already filled in. In a sheet with a column per day an empty column does not count.
pub fn filled_days(region: &Region, days: &[Option<NaiveDate>]) -> BTreeSet<NaiveDate> {
    let measure = |h: &String| match &region.layout {
        model::Layout::Cross { measures } => measures.contains(h),
        _ => true,
    };
    let looked: Vec<usize> = (0..region.fields.len())
        .filter(|i| !region.fields[*i].derived && measure(&region.fields[*i].heading))
        .collect();
    region
        .rows
        .iter()
        .zip(days)
        .filter(|(r, _)| {
            let wrote = |i: &usize| {
                r.cells
                    .get(*i)
                    .is_some_and(|c| !c.formula && !c.value.is_blank())
            };
            looked.iter().any(wrote)
        })
        .filter_map(|(_, d)| *d)
        .collect()
}

/// Which columns read from the layout tell rows of one date apart, so that a new row cannot do without.
pub fn places(region: &Region, days: &[Option<NaiveDate>]) -> Vec<bool> {
    let several = |c: usize| {
        let mut first: HashMap<NaiveDate, &Value> = HashMap::new();
        region.rows.iter().zip(days).any(|(r, d)| {
            let (Some(cell), Some(d)) = (r.cells.get(c), d) else {
                return false;
            };
            *first.entry(*d).or_insert(&cell.value) != &cell.value
        })
    };
    (0..region.fields.len())
        .map(|c| region.fields[c].derived && several(c))
        .collect()
}

/// The report date of each record: a date the reader derived, else the column the rule says is the date,
/// else the first column that holds dates.
pub fn record_days(region: &Region, finding: Option<&Finding>) -> Vec<Option<NaiveDate>> {
    let Some(c) = day_column(region, finding) else {
        return vec![None; region.rows.len()];
    };
    region
        .rows
        .iter()
        .map(|r| r.cells.get(c).and_then(|x| x.value.as_date()))
        .collect()
}
pub fn day_column(region: &Region, finding: Option<&Finding>) -> Option<usize> {
    let dates = |c: usize| {
        let n = region
            .rows
            .iter()
            .filter(|r| r.cells.get(c).is_some_and(|x| x.value.as_date().is_some()))
            .count();
        n > 0 && n as f64 >= 0.8 * region.rows.len() as f64
    };
    let by_rule = || {
        let f = finding?;
        if let Some(w) = &f.sql {
            let day = w.day.as_ref()?;
            let h = &w.columns.iter().find(|c| &c.1 == day)?.0;
            return region.fields.iter().position(|x| &x.heading == h);
        }
        let day = (f.rowset.as_ref()?.day.as_ref())
            .filter(|d| d.window == Window::Same)
            .map(|d| &d.date);
        let is_day = |e: &Expr| match e {
            Expr::ReportDate => true,
            Expr::Call {
                f: Func::DateOnly,
                args,
            } => args.first() == day,
            e => Some(e) == day,
        };
        let hit = f
            .fields
            .iter()
            .find(|x| matches!(&x.source, Source::Rule(e) if is_day(e)))?;
        region.fields.iter().position(|x| x.heading == hit.heading)
    };
    // The month of a sheet is a date too, but not the day of its rows.
    let months = |c: usize| {
        let mut all = region
            .rows
            .iter()
            .filter_map(|r| r.cells.get(c)?.value.as_date());
        all.all(|d| d.day() == 1)
    };
    let all: Vec<usize> = (0..region.fields.len()).filter(|c| dates(*c)).collect();
    let derived = |c: &&usize| region.fields[**c].derived;
    by_rule()
        .filter(|c| all.contains(c))
        .or_else(|| all.iter().filter(derived).find(|c| !months(**c)).copied())
        .or_else(|| all.iter().find(|c| !months(**c)).copied())
        .or_else(|| all.first().copied())
}

fn shown(
    region: &Region,
    record: usize,
    c: usize,
    days: &[Option<NaiveDate>],
    db: Option<&Value>,
) -> Shown {
    let cell = &region.rows[record].cells[c];
    Shown {
        at: cell.at.clone(),
        day: days.get(record).copied().flatten(),
        row: row_name(region, record, c),
        book: to_json(&cell.value),
        db: db.map(to_json).unwrap_or(Json::Null),
    }
}
/// What a person finds the row by: the name above its block of columns, then the first columns in words, else the
/// first whole numbers.
pub fn row_name(region: &Region, record: usize, not: usize) -> String {
    let cells = &region.rows[record].cells;
    let pick = |derived: bool, words: bool| {
        let fields = region.fields.iter().zip(cells).enumerate();
        fields.filter(move |(i, (f, cell))| {
            let fits = match &cell.value {
                Value::Text(t) => words && !t.trim().is_empty(),
                Value::Int(_) => !words,
                _ => false,
            };
            fits && *i != not && f.derived == derived
        })
    };
    let say = |v: &Value| super::wire::say(v, Default::default());
    let mut parts: Vec<String> = pick(true, true)
        .chain(pick(false, true))
        .map(|(_, (_, c))| say(&c.value))
        .collect();
    if parts.is_empty() {
        parts = pick(false, false)
            .map(|(_, (_, c))| say(&c.value))
            .collect();
    }
    parts.truncate(2);
    parts.join(" · ")
}

fn sort_key(v: &Value) -> Option<String> {
    if v.is_blank() {
        return None;
    }
    Some(match (v.as_date(), v) {
        (Some(d), _) => d.to_string(),
        (_, Value::Text(t)) => t
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase(),
        (_, v) => format!("{:.2}", v.as_f64().unwrap_or(0.0)),
    })
}
/// Pair each record with the made row that agrees on most columns, rarest agreement first, one to one.
/// `columns` are (field of the region, column of the made rows).
pub fn align(
    region: &Region,
    days: &[Option<NaiveDate>],
    made: &[super::Made],
    columns: &[(usize, usize)],
) -> Aligned {
    let mut index: HashMap<(usize, String), Vec<usize>> = HashMap::new();
    for (m, row) in made.iter().enumerate() {
        for (i, (_, c)) in columns.iter().enumerate() {
            if let Some(k) = row.cells.get(*c).and_then(sort_key) {
                index.entry((i, k)).or_default().push(m);
            }
        }
    }
    let n = made.len().max(1) as f64;
    let mut found: Vec<(f64, usize, usize)> = vec![];
    for (r, rec) in region.rows.iter().enumerate() {
        let day = days.get(r).copied().flatten();
        // The three rarest things this record says lead to the rows it could be.
        let mut hits: Vec<&Vec<usize>> = columns
            .iter()
            .enumerate()
            .filter_map(|(i, (f, _))| index.get(&(i, sort_key(&rec.cells.get(*f)?.value)?)))
            .collect();
        hits.sort_by_key(|h| h.len());
        let mut seen: Vec<usize> = hits
            .iter()
            .take(3)
            .flat_map(|h| h.iter().copied().take(3000))
            .collect();
        seen.sort_unstable();
        seen.dedup();
        let mut mine: Vec<(f64, usize, usize)> = vec![];
        for m in seen {
            if let (Some(a), Some(b)) = (day, made[m].day) {
                if a != b {
                    continue;
                }
            }
            let mut score = 0.0;
            let mut equal = 0;
            for (i, (f, c)) in columns.iter().enumerate() {
                let (Some(a), Some(b)) = (rec.cells.get(*f), made[m].cells.get(*c)) else {
                    continue;
                };
                if !a.value.is_blank() && same(&a.value, b, region.fields[*f].decimals) {
                    let often = sort_key(b)
                        .and_then(|k| index.get(&(i, k)))
                        .map_or(1, Vec::len);
                    score += 0.1 + (n / often as f64).ln();
                    equal += 1;
                }
            }
            if equal > 0 {
                mine.push((score, r, m));
            }
        }
        mine.sort_by(|a, b| b.0.total_cmp(&a.0));
        mine.truncate(12);
        found.extend(mine);
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut rec_used = vec![false; region.rows.len()];
    let mut row_used = vec![false; made.len()];
    let mut out = Aligned::default();
    for (_, r, m) in found {
        if !rec_used[r] && !row_used[m] {
            rec_used[r] = true;
            row_used[m] = true;
            out.pairs.push((r, m));
        }
    }
    out.pairs.sort_unstable();
    out.only_in_book = (0..rec_used.len()).filter(|r| !rec_used[*r]).collect();
    out.only_in_db = (0..row_used.len()).filter(|m| !row_used[*m]).collect();
    out
}

/// Run the rules over the dates of the old files and set each column beside what staff wrote.
/// `exprs` are (field of the region, rule).
pub fn compare(
    engine: &mut dyn Engine,
    company: &super::Company,
    region: &Region,
    finding: &Finding,
    basis: &super::Basis,
    exprs: &[(usize, Expr)],
) -> Result<(Vec<Checked>, Aligned, Vec<super::Made>), String> {
    let days = record_days(region, Some(finding));
    let mut known: Vec<NaiveDate> = days.iter().flatten().copied().collect();
    known.sort_unstable();
    known.dedup();
    if known.is_empty() {
        return Err("the old file has no dates to test on".into());
    }
    let only: Vec<Expr> = exprs.iter().map(|e| e.1.clone()).collect();
    let mut made = super::written::rows(engine, basis, &only, &company.when(known))?;
    if basis.written().is_some() {
        let kinds = habits(region);
        for m in &mut made {
            for ((f, _), v) in exprs.iter().zip(&mut m.cells) {
                *v = super::written::fit(std::mem::take(v), &kinds[*f]);
            }
        }
    }
    let columns: Vec<_> = exprs.iter().enumerate().map(|(i, e)| (e.0, i)).collect();
    let aligned = align(region, &days, &made, &columns);
    let checked = columns
        .iter()
        .map(|(f, c)| {
            let mut out = Checked::default();
            // Newest first: those are the ones people remember.
            for (r, m) in aligned.pairs.iter().rev() {
                let (Some(cell), Some(db)) =
                    (region.rows[*r].cells.get(*f), made[*m].cells.get(*c))
                else {
                    continue;
                };
                if cell.value.is_blank() && db.is_blank() {
                    continue;
                }
                out.cells += 1;
                if same(&cell.value, db, region.fields[*f].decimals) {
                    out.matched += 1;
                    let fresh = !out.examples.iter().any(|e| e.db == to_json(db));
                    if out.examples.len() < EXAMPLES && fresh {
                        out.examples.push(shown(region, *r, *f, &days, Some(db)));
                    }
                } else if out.exceptions.len() < EXCEPTIONS {
                    out.exceptions.push(shown(region, *r, *f, &days, Some(db)));
                }
            }
            out
        })
        .collect();
    Ok((checked, aligned, made))
}

/// Columns that tell the records of a table apart, so that a typed value finds its row again tomorrow.
pub fn row_key(rule: &RowRule, db: &Database) -> Vec<Expr> {
    if !rule.group_by.is_empty() {
        return rule.group_by.clone();
    }
    let col = |c: &str| Expr::Col {
        alias: "row".into(),
        column: c.into(),
    };
    let Some(t) = db.tables.iter().find(|t| t.name == rule.table) else {
        return vec![];
    };
    let declared: Vec<_> = t.columns.iter().filter(|c| c.primary_key).collect();
    if !declared.is_empty() {
        return declared.iter().map(|c| col(&c.name)).collect();
    }
    let sig = |cs: &[&Column]| -> bool {
        let mut seen = std::collections::HashSet::new();
        (0..t.rows).all(|i| {
            let k: String = cs
                .iter()
                .map(|c| text::value(c.cells.get(i).unwrap_or(&Value::Null)) + "|")
                .collect();
            seen.insert(k)
        })
    };
    let useful: Vec<&Column> = t
        .columns
        .iter()
        .filter(|c| {
            !matches!(c.kind, Kind::Num | Kind::Bool) && !c.cells.iter().any(Value::is_blank)
        })
        .take(12)
        .collect();
    for c in &useful {
        if sig(&[c]) {
            return vec![col(&c.name)];
        }
    }
    for (i, a) in useful.iter().enumerate() {
        for b in &useful[i + 1..] {
            if sig(&[a, b]) {
                return vec![col(&a.name), col(&b.name)];
            }
        }
    }
    // Nothing is unique: everything steady together, and equal rows are counted 1, 2, 3.
    useful.iter().map(|c| col(&c.name)).collect()
}
