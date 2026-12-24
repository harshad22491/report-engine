//! Runs a definition for the dates of the old workbooks and compares cell by cell.
//! Of the dates kept aside it says only how much is right.
use crate::alarm;
use crate::ask::{log, mask_of, problem, save_mask, short};
use crate::def::{load, same_name, Def, Verdict};
use crate::mask::{amounts, Mask};
use crate::work::{aside, Report, Work};
use crate::{text, Args, Res};
use chrono::{Datelike, Days, Months, NaiveDate};
use find::cell::{agree, clean, decimals, key, number, round, show, text_date, Key, BLANK};
use find::reg::{Fld, Is, Reg};
use model::*;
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
    /// At least `share` right; one slip is allowed among eight or more, two among twenty.
    fn holds(&self, share: f64) -> bool {
        let slips = [8, 20].iter().filter(|n| self.all >= **n).count();
        self.rate() >= share || self.all - self.right <= slips && slips > 0
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Say {
    Accepted,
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
}
#[derive(Clone, Debug, Default)]
pub struct RowsResult {
    pub open: Tally,
    pub open_extra: usize,
    pub kept: Tally,
    pub kept_extra: usize,
    pub ok: bool,
    pub why: String,
}
/// A line of the workbook and a row of the SELECT that say the same thing.
type Pair = (usize, usize);

pub struct Proof {
    pub rows: RowsResult,
    pub columns: Vec<ColumnResult>,
    pub finding: Finding,
    /// Every difference on open dates, one per line, for `diff/NAME.tsv`.
    pub differences: String,
    /// For the analyst; masked, and never about the dates kept aside.
    pub text: String,
    pub done: bool,
}

pub fn prove(a: &[String]) -> Res<()> {
    let a = Args::new(a, &[])?;
    a.only(&["work", "out", "examples"])?;
    let w = Work::find(a.get("work"))?;
    let examples: usize = a
        .get("examples")
        .map_or(Ok(3), str::parse)
        .map_err(|_| "--examples needs a number")?;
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
    let mut s = source::open(&w.p.db).map_err(text)?;
    let mut tries: BTreeMap<String, Vec<u64>> = w.kept("tries.json").unwrap_or_default();
    let mut findings: BTreeMap<String, Finding> = w.kept("proved.json").unwrap_or_default();
    let mut short_list = vec![];
    let brief = which.len() > 1;
    for r in &which {
        let raw = regions.iter().find(|g| g.id == r.region).ok_or_else(|| {
            format!(
                "{}: the workbooks have changed; run `engine open` again",
                r.name
            )
        })?;
        let d = match load(&w, &r.name, &m) {
            Ok(d) => d,
            Err(e) => {
                println!("{}: {e}\n", r.name);
                short_list.push(format!("{}: no definition", r.name));
                continue;
            }
        };
        if let Some(why) = &d.skip {
            println!("== {}: left out: {why}\n", r.name);
            short_list.push(format!("{}: left out", r.name));
            findings.remove(&r.region);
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
            r,
            &d,
            &mut m,
            if brief { 0 } else { examples },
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
                let sure = |c: &ColumnResult| c.say == Say::Accepted;
                let typed = |c: &ColumnResult| c.verdict == Some(Verdict::Typed);
                let selected = |c: &ColumnResult| c.verdict.as_ref().is_some_and(|v| v.selects());
                short_list.push(format!(
                    "{}: {} columns: {} from the database, {} formula or fixed, {} typed, {} NOT SURE; rows {}{}",
                    r.name,
                    p.columns.len(),
                    count(&|c| sure(c) && selected(c)),
                    count(&|c| sure(c) && !selected(c) && !typed(c)),
                    count(&typed),
                    count(&|c| !sure(c)),
                    if p.rows.ok {
                        "accepted"
                    } else {
                        "NOT accepted"
                    },
                    if p.done { "" } else { "  <-- open" }
                ));
                findings.insert(r.region.clone(), p.finding);
            }
            Err(e) => {
                println!("{}: {e}\n", r.name);
                short_list.push(format!("{}: could not be checked", r.name));
            }
        }
    }
    w.keep("tries.json", &tries)?;
    w.keep("proved.json", &findings)?;
    save_mask(&w, &mut m)?;
    if brief {
        println!("SUMMARY\n  {}", short_list.join("\n  "));
    }
    if let Some(out) = a.get("out") {
        let all: Vec<&Finding> =
            w.p.reports
                .iter()
                .filter_map(|r| findings.get(&r.region))
                .collect();
        std::fs::write(out, serde_json::to_vec_pretty(&all).map_err(text)?).map_err(text)?;
        println!(
            "{} reports written to {out}, for the app. It holds real values: not for an AI.",
            all.len()
        );
    }
    Ok(())
}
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
}
fn run(
    s: &mut dyn source::Source,
    sql: &str,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Made, source::Error> {
    *s.limits() = source::Limits {
        rows: 1_000_000,
        seconds: 60,
        ..source::Limits::default()
    };
    let r = match s.select(sql, from, to) {
        Ok(r) => r,
        // too much for one go: month by month
        Err(source::Error::Timeout(t)) if (to - from).num_days() > 31 => {
            let mut all: Option<Made> = None;
            let mut a = from;
            while a <= to {
                let next = a
                    .with_day(1)
                    .and_then(|d| d.checked_add_months(Months::new(1)));
                let Some(next) = next else {
                    return Err(source::Error::Timeout(t));
                };
                let z = (next - Days::new(1)).min(to);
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
    Ok(Made {
        names: r.table.columns.iter().map(|c| c.name.clone()).collect(),
        rows: (0..r.table.rows)
            .map(|i| r.table.columns.iter().map(|c| clean(&c.cells[i])).collect())
            .collect(),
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
) -> Res<Proof> {
    let mut reg = Reg::new(raw);
    let kept = aside(&mut reg, r);
    let n = reg.n();
    let field = |h: &str| same_name(h, reg.f.iter().map(|f| f.heading.as_str()));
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
    let mut verdicts: Vec<Option<Verdict>> = vec![None; reg.f.len()];
    for (h, v, _) in &d.columns {
        verdicts[field(h).unwrap()] = Some(v.clone());
    }
    let selects = verdicts.iter().flatten().any(|v| v.selects());

    // the dates of the workbook, without slips of the finger
    let mut days: Vec<NaiveDate> = reg.d.iter().flatten().copied().collect();
    days.sort();
    let monthly = !days.is_empty() && days.iter().all(|d| d.day() == 1);
    let far = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
    let (mut from, mut to) = (far(1990, 1, 1), far(2099, 12, 31));
    if !days.is_empty() {
        let e = days.len() / 200;
        let (a, z) = (days[e], days[days.len() - 1 - e]);
        from = *days.iter().find(|d| **d + Days::new(45) >= a).unwrap_or(&a);
        to = *days
            .iter()
            .rev()
            .find(|d| **d <= z + Days::new(45))
            .unwrap_or(&z);
        if monthly {
            to = to + Months::new(1) - Days::new(1);
        }
    }
    let inside = |i: usize| reg.d[i].is_none_or(|d| d >= from && d <= to);

    let mut out = String::new();
    let mut alarms: Vec<(alarm::Kind, String)> = vec![];
    let mut made = Made {
        names: vec![],
        rows: vec![],
        seconds: 0.0,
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
        made = run(s, &d.sql, from, to).map_err(|e| problem(&e, m, &d.shown))?;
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
    let day_name = d.day.clone().or_else(|| r.day.clone());
    let day_col = day_name
        .as_deref()
        .and_then(col_of)
        .or_else(|| col_of("report date"));
    if selects && r.day.is_some() && day_col.is_none() {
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
    if selects && r.day.is_some() && made_day.iter().any(|d| d.is_none()) {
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
    let lines: Vec<usize> = (0..n).filter(|i| inside(*i)).collect();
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
    let late = |x: usize| match r.cut {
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
    rows.kept_extra = extra.iter().filter(|x| late(**x)).count();
    rows.open_extra = extra.len() - rows.kept_extra;
    let few_extra = |e: usize, of: usize| e * 20 <= of || of >= 8 && e <= 1;
    rows.ok = selects
        && rows.kept.holds(0.95)
        && rows.open.holds(0.85)
        && (d.rows_by_people || few_extra(rows.kept_extra, rows.kept.all));
    if !selects {
        rows.why = "nothing comes from the database".into();
    } else if !rows.ok {
        rows.why = if !rows.kept.holds(0.95) {
            "lines are missing on the dates kept aside"
        } else if !rows.open.holds(0.85) {
            "lines are missing"
        } else {
            "too many extra rows on the dates kept aside"
        }
        .into();
    }

    // does one day alone give the same rows?
    if selects && !days.is_empty() {
        let mut uniq = days.clone();
        uniq.retain(|d| *d >= from && *d <= to);
        uniq.dedup();
        let mut bad = vec![];
        let mut nothing = 0;
        for q in [uniq.len() / 3, uniq.len() / 2, uniq.len() - 1] {
            let a = uniq[q];
            let z = if monthly {
                a + Months::new(1) - Days::new(1)
            } else {
                a
            };
            let one = run(s, &d.sql, a, z).map_err(|e| problem(&e, m, &d.shown))?;
            let sum = |rows: &mut dyn Iterator<Item = &Vec<Value>>| {
                let mut k: Vec<Vec<Key>> = rows
                    .map(|r| cols.iter().map(|c| key(&r[at[*c].unwrap()])).collect())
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
            rows.why =
                "one day alone gives other rows than the same day within a longer period".into();
            let shown: Vec<String> = bad
                .iter()
                .filter(|d| r.cut.is_none_or(|c| **d < c))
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

    // columns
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
                for (l, q) in &pairs {
                    count(&mut c, *l, same(f, &f.y[*l], &made.rows[*q][x]));
                }
                c.beyond = beyond(f, &pairs, &made, x, (c.open.right + c.kept.right) as f64);
                judge(&mut c, v == &Verdict::First, single);
                let bad: Vec<Pair> = pairs
                    .iter()
                    .copied()
                    .filter(|(l, q)| !kept[*l] && !same(f, &f.y[*l], &made.rows[*q][x]))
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
                let settled = v == &Verdict::Sql && c.say == Say::Accepted;
                if examples > 0 && !bad.is_empty() && (!settled || bad.len() >= 8) {
                    let t = differences(&reg, i, &pairs, &bad, &made, x, &kept, &keys, m, examples);
                    // mistakes of people differ from each other: a pattern means a wrong rule nearby
                    let slipped = |l: &str| {
                        ["x 10", "x 100", "x 0.1", "x 0.01"]
                            .iter()
                            .any(|p| l.ends_with(p))
                    };
                    if !settled {
                        notes.push(t);
                    } else if t.lines().any(|l| l.starts_with("  ->") && !slipped(l)) {
                        // the same step again and again is never a slip of the hand
                        let step = t.lines().any(|l| {
                            l.contains(" times ")
                                && (l.contains("workbook = SELECT") || l.contains("days later"))
                                && !slipped(l)
                        });
                        c.why = if step {
                            c.say = Say::NotSure;
                            "the differences are the same step again and again: another rule is nearer"
                        } else {
                            "but its differences have something in common, see below: is another rule nearer?"
                        }
                        .into();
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
        columns.push(c);
    }

    // what it says
    let who = |b: bool| if b { "ACCEPTED" } else { "NOT ACCEPTED" };
    out += &format!("== {}  ({})\n", r.name, m.text(&raw.id));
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
            } else if c.say == Say::Accepted {
                "ACCEPTED"
            } else {
                "NOT SURE"
            },
            if c.why.is_empty() {
                String::new()
            } else {
                format!(": {}", c.why)
            }
        );
    }
    for (_, a) in &alarms {
        out += &format!("ALARM {}\n", m.message(a, &d.sql));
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
            );
        }
        let more: Vec<usize> = extra.iter().copied().filter(|x| !late(*x)).collect();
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
        if !notes.is_empty() {
            out += &format!("All differences on open dates: diff/{}.tsv\n", r.name);
        }
    }

    let finding = report(
        raw,
        &reg,
        d,
        &columns,
        &rows,
        &pairs,
        &made,
        &at,
        &extra,
        &keys,
        &made_day,
        s.dialect(),
        day_col,
    );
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
    if examples > 0 && !told.is_empty() {
        out += &format!("Likely mistakes in the old workbook, open dates: {} (do not bend the SELECT to fit them)\n", told.len());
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
    let done = (rows.ok || !selects) && columns.iter().all(|c| c.say == Say::Accepted);
    if done {
        out += "All settled.\n";
    }
    Ok(Proof {
        differences: all_differences,
        rows,
        columns,
        finding,
        text: out,
        done,
    })
}

fn judge(c: &mut ColumnResult, first: bool, single: bool) {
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
    } else if !k.holds(0.95) {
        if o.holds(0.95) {
            format!("fits the open dates, fails on the {} lines kept aside: a rule that changed, or a wrong one", k.all)
        } else {
            "not right often enough".into()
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
        String::new()
    };
}
fn accept_plain(c: &mut ColumnResult, no: &str) {
    if c.open.holds(0.93) && (c.kept.all == 0 || c.kept.holds(0.93)) {
        c.say = Say::Accepted;
    } else {
        c.why = no.into();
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
        format!("\"{}\"", short(s))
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
fn common(reg: &Reg, bad: &[usize], all: &[usize], own: usize, m: &mut Mask) -> String {
    if bad.len() < 4 || bad.len() * 10 > all.len() * 9 {
        return String::new();
    }
    let is: HashSet<usize> = bad.iter().copied().collect();
    let good = all.len() - bad.len();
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
        if b >= 0.9 && g <= 0.35 && bad.len() as f64 * b >= g * good as f64 {
            out += &format!("  -> only up to {hi}: did the rule change soon after? Look at the lines around it\n");
        }
        let (b, g) = fits(&|l| reg.d[l].is_some_and(|x| x >= lo));
        if b >= 0.9 && g <= 0.35 && bad.len() as f64 * b >= g * good as f64 {
            out += &format!("  -> only from {lo} on: did the rule change then or shortly before? Look at the lines around it\n");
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
        if g <= 0.3 && told < 2 {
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
    let most = |k: usize| k * 10 >= n * 7 && k >= 3;
    let v: Vec<(&Value, &Value)> = bad
        .iter()
        .map(|(l, q)| (&f.y[*l], &made.rows[*q][x]))
        .collect();
    let count = |t: &dyn Fn(&Value, &Value) -> bool| v.iter().filter(|(y, s)| t(y, s)).count();
    let empty = count(&|y, s| y.is_blank() && !s.is_blank());
    let zero = count(&|y, s| y.is_blank() && number(s) == Some(0.0));
    let nothing = count(&|y, s| s.is_blank() && !y.is_blank());
    if zero > 2 && zero * 2 > n {
        out += &format!("  -> {zero} times the workbook is empty where the SELECT gives 0\n");
    } else if empty > 2 && empty * 4 > n {
        out += &format!("  -> {empty} times the workbook is empty and the SELECT is not\n");
    }
    if nothing > 2 && nothing * 4 > n {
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
    let open: Vec<usize> = pairs.iter().map(|p| p.0).filter(|l| !kept[*l]).collect();
    out += &common(
        reg,
        &bad.iter().map(|p| p.0).collect::<Vec<_>>(),
        &open,
        i,
        m,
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
        let sure = (c.kept.right as f64 + 1.0) / (c.kept.all as f64 + 2.0);
        let (source, confidence, explain) = match (&c.verdict, ok) {
            (Some(Verdict::Sql), true) if rows.ok => (
                Source::Rule(from_sql()),
                sure.min(c.beyond),
                format!("From the database. {rate}"),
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
            (_, _) => {
                let why = match (ok, c.why.is_empty()) {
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
            explain: if note.is_empty() {
                explain
            } else {
                format!("{note} {explain}")
            },
        });
        if c.verdict == Some(Verdict::Sql) && ok {
            out.mistakes
                .extend(wrong_cells(reg, i, pairs, made, at[i].unwrap()));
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
    }
    out
}
fn wrong_cells(reg: &Reg, i: usize, pairs: &[Pair], made: &Made, x: usize) -> Vec<Mistake> {
    let f = &reg.f[i];
    let known: HashSet<Key> = pairs
        .iter()
        .filter(|(l, q)| same(f, &f.y[*l], &made.rows[*q][x]))
        .map(|p| f.keys[p.0])
        .collect();
    let mut out = vec![];
    let mut above: Option<(usize, &Value)> = None;
    for (l, q) in pairs {
        let v = &made.rows[*q][x];
        if !same(f, &f.y[*l], v) {
            let up = above.filter(|a| a.0 + 1 == *l).map(|a| a.1);
            let (kind, explain, confidence) =
                find::mistakes::judge(f, &f.y[*l], v, up, known.contains(&f.keys[*l]));
            out.push(Mistake {
                at: reg.at(i, *l).to_string(),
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
