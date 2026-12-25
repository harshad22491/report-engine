//! Marks the engine's work on a practice company against its answers (docs/BENCH.md).
use crate::run;
use chrono::{Datelike, NaiveDate};
use model::*;
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

#[derive(Deserialize)]
struct Answers {
    reports: Vec<Report>,
    #[serde(default)]
    planted: Vec<Planted>,
}
#[derive(Deserialize)]
struct Report {
    name: String,
    workbook: String,
    exam: [NaiveDate; 2],
    key: Vec<String>,
    columns: Vec<Column>,
    exam_rows: Vec<serde_json::Map<String, serde_json::Value>>,
}
#[derive(Deserialize)]
struct Column {
    heading: String,
    source: String,
    #[serde(default)]
    rule: String,
}
#[derive(Deserialize)]
struct Planted {
    workbook: String,
    at: String,
    kind: MistakeKind,
    #[serde(default)]
    right: serde_json::Value,
}

fn bare(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || *c == '%')
        .collect::<String>()
        .to_uppercase()
}
/// Same heading, whatever stands above it on the sheet.
fn same_heading(book: &str, want: &str) -> bool {
    bare(book) == bare(want)
        || book
            .rsplit(" / ")
            .next()
            .is_some_and(|l| bare(l) == bare(want))
        || book
            .split(" / ")
            .next()
            .is_some_and(|l| bare(l) == bare(want))
}
fn norm(v: &serde_json::Value) -> Value {
    match v {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => n
            .as_i64()
            .map_or_else(|| Value::Num(n.as_f64().unwrap_or(0.0)), Value::Int),
        v => {
            let s = v.as_str().unwrap_or("").trim();
            if s.is_empty() {
                return Value::Null;
            }
            if s.len() == 10 {
                if let Ok(d) = s.parse::<NaiveDate>() {
                    return Value::Date(d);
                }
            }
            Value::text(s)
        }
    }
}
fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Text(t) => t.trim().parse().ok(),
        v => v.as_f64(),
    }
}
fn same(want: &Value, got: &Value) -> bool {
    if want.is_blank() || got.is_blank() {
        return want.is_blank() && got.is_blank();
    }
    if let (Some(a), Some(b)) = (want.as_date(), got.as_date()) {
        return a == b;
    }
    if let (Some(a), Some(b)) = (number(want), number(got)) {
        return (a - b).abs() < 0.0051;
    }
    let t = |v: &Value| match v {
        Value::Text(t) => t.split_whitespace().collect::<Vec<_>>().join(" "),
        v => run::value(v).to_string().trim_matches('"').to_string(),
    };
    t(want) == t(got)
}
fn key(vs: &[Value]) -> String {
    vs.iter()
        .map(|v| match (v.as_date(), number(v)) {
            (Some(d), _) => d.to_string(),
            (_, Some(x)) => format!("{x}"),
            _ => match v {
                Value::Text(t) => t
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_uppercase(),
                _ => String::new(),
            },
        })
        .collect::<Vec<_>>()
        .join("|")
}

#[derive(Default)]
struct Total {
    columns: usize,
    right: usize,
    refused: usize,
    wrong: usize,
    near: usize,
}

fn nothing(heading: &str) -> FieldFinding {
    FieldFinding {
        heading: heading.into(),
        source: Source::Unsure {
            best: None,
            why: "not among the given findings".into(),
        },
        confidence: 0.0,
        score: Score::default(),
        explain: String::new(),
    }
}
pub fn score(
    dir: &Path,
    opts: &find::Opts,
    only: Option<String>,
    given: Option<String>,
    progress: find::Progress,
) -> Result<(), String> {
    let verbose = opts.verbose;
    let path = |p: &str| dir.join(p).to_string_lossy().to_string();
    let answers: Answers = serde_json::from_slice(
        &std::fs::read(path("exam/answers.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let start = std::time::Instant::now();
    let store = crate::load_store(&path("db.sqlite"), None)?;
    let mut regions = crate::load_books(&path("books"))?;
    let loaded = start.elapsed().as_secs_f32();
    if let Some(o) = &only {
        let books: HashSet<String> = answers
            .reports
            .iter()
            .filter(|r| r.name.to_lowercase().contains(&o.to_lowercase()))
            .map(|r| r.workbook.clone())
            .collect();
        regions.retain(|r| books.contains(&r.workbook));
    }
    let findings = match given {
        None => find::find_in(&store, &regions, opts, progress),
        Some(p) => {
            let all: Vec<Finding> =
                serde_json::from_slice(&std::fs::read(&p).map_err(|e| format!("{p}: {e}"))?)
                    .map_err(|e| format!("{p}: {e}"))?;
            let of = |r: &Region| {
                let f = all.iter().find(|f| f.region == r.id).cloned();
                let known = f.is_some();
                let mut f = f.unwrap_or_default();
                f.region = r.id.clone();
                if !known {
                    f.fields = r.fields.iter().map(|x| nothing(&x.heading)).collect();
                }
                f
            };
            regions.iter().map(of).collect()
        }
    };
    let seconds = start.elapsed().as_secs_f32();
    let (tables, rows) = (
        store.tables.len(),
        store.tables.iter().map(|t| t.rows).sum::<usize>(),
    );
    drop(store);
    let mut needs = (BTreeSet::new(), BTreeSet::new());
    for f in &findings {
        let n = run::needs(f);
        needs.0.extend(n.0);
        needs.1.extend(n.1);
    }
    let db = crate::load_db(&path("db.sqlite"), Some(&needs))?;
    let company = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    println!("# {company}: {} tables, {} rows, {} regions, loaded in {loaded:.1} s, all in {seconds:.1} s", tables, rows, regions.len());
    let mut total = Total::default();
    let (mut found_all, mut want_all, mut extra_all) = (0, 0, 0);
    let mut rows_pass = 0;
    let reports: Vec<&Report> = answers
        .reports
        .iter()
        .filter(|r| {
            only.as_ref()
                .is_none_or(|o| r.name.to_lowercase().contains(&o.to_lowercase()))
        })
        .collect();
    for r in &reports {
        // the region that has most of the headings
        let at = regions
            .iter()
            .enumerate()
            .filter(|(_, g)| {
                g.workbook == r.workbook
                    || g.workbook.starts_with(r.workbook.trim_end_matches(".xlsx"))
            })
            .map(|(i, g)| {
                (
                    r.columns
                        .iter()
                        .filter(|c| {
                            g.fields
                                .iter()
                                .any(|f| same_heading(&f.heading, &c.heading))
                        })
                        .count(),
                    g.rows.len(),
                    i,
                )
            })
            .max();
        println!("\n## {} ({})", r.name, r.workbook);
        let Some((_, _, i)) = at.filter(|a| a.0 > 0) else {
            println!("  no region found for it");
            total.columns += r.columns.len();
            total.refused += r.columns.len();
            want_all += r.exam_rows.len();
            continue;
        };
        let (region, f) = (&regions[i], &findings[i]);
        let field = |h: &str| {
            let exact = f.fields.iter().position(|x| bare(&x.heading) == bare(h));
            let near = || f.fields.iter().position(|x| same_heading(&x.heading, h));
            // the one figure of a grid stands under dates, not under a name
            let only = || match &region.layout {
                Layout::Cross { measures } if measures.len() <= 1 => {
                    f.fields.iter().position(|x| x.heading == "Value")
                }
                _ => None,
            };
            let spare = |i: &usize| {
                !r.columns
                    .iter()
                    .any(|c| bare(&c.heading) == bare(&f.fields[*i].heading))
            };
            // a name written above a block, or on the tab, has no heading of its own
            let above = || {
                r.key.iter().any(|k| bare(k) == bare(h)).then(|| {
                    let named = |x: &&str| ["Group", "Sheet"].contains(x);
                    f.fields.iter().position(|x| named(&x.heading.as_str()))
                })?
            };
            exact
                .or_else(near)
                .or_else(|| only().or_else(above).filter(spare))
        };
        // the rows of the exam, made by the rule
        let monthly = f
            .rowset
            .as_ref()
            .and_then(|r| r.day.as_ref())
            .is_some_and(|d| d.window == Window::SameMonth);
        let want_days: BTreeSet<NaiveDate> = r
            .exam_rows
            .iter()
            .flat_map(|x| r.key.iter().filter_map(|k| norm(x.get(k)?).as_date()))
            .collect();
        let open = f
            .rowset
            .as_ref()
            .and_then(|r| r.day.as_ref())
            .is_some_and(|d| d.window == Window::UpTo);
        let by_month = r.key.iter().any(|k| k.to_uppercase().contains("MONTH"));
        let first = |v: Value| match v.as_date() {
            Some(d) if by_month => Value::Date(d.with_day(1).unwrap()),
            _ => v,
        };
        let dates = if monthly || by_month {
            None
        } else if open && !want_days.is_empty() {
            Some(want_days.into_iter().collect())
        } else {
            None
        };
        let period = Period {
            from: r.exam[0],
            to: r.exam[1],
        };
        let made = match &f.sql {
            Some(_) => crate::written::rows(&path("db.sqlite"), f, period),
            None => run::rows(&db, f, period, dates),
        };
        let made = match made {
            Ok(m) => m,
            Err(e) => {
                println!("  rows: {e}");
                vec![]
            }
        };
        let day_field = |h: &str| {
            field(h).is_none_or(|i| {
                region.fields[i].derived
                    && !matches!(f.fields[i].source, Source::Rule(ref e) if *e != Expr::ReportDate)
            })
        };
        let key_at: Vec<Option<usize>> = r.key.iter().map(|k| field(k)).collect();
        let mut by_key: HashMap<String, usize> = HashMap::new();
        for (mi, m) in made.iter().enumerate() {
            let k: Vec<Value> = r
                .key
                .iter()
                .zip(&key_at)
                .map(|(h, at)| {
                    let v = at.map(|i| m.values[i].clone()).filter(|v| !v.is_blank());
                    first(v.unwrap_or(
                        if day_field(h)
                            || h.to_uppercase().contains("DATE")
                            || h.to_uppercase().contains("MONTH")
                        {
                            Value::Date(if monthly {
                                m.date.with_day(1).unwrap()
                            } else {
                                m.date
                            })
                        } else {
                            Value::Null
                        },
                    ))
                })
                .collect();
            by_key.entry(key(&k)).or_insert(mi);
        }
        let mut pairs: Vec<(usize, usize)> = vec![];
        for (ei, e) in r.exam_rows.iter().enumerate() {
            let k: Vec<Value> = r
                .key
                .iter()
                .map(|k| first(e.get(k).map_or(Value::Null, norm)))
                .collect();
            if let Some(m) = by_key.get(&key(&k)) {
                pairs.push((ei, *m));
            }
        }
        let (want, have) = (r.exam_rows.len(), pairs.len());
        let by_people = f.sql.as_ref().is_some_and(|s| s.rows_by_people);
        let extra = if by_people {
            0
        } else {
            made.len() - have.min(made.len())
        };
        let pass = have * 100 >= want * 98 && extra * 100 <= want * 2;
        rows_pass += pass as usize;
        found_all += have;
        want_all += want;
        extra_all += extra;
        println!(
            "  rows: {have} of {want} found, {extra} extra{}   (training {}/{} +{})",
            if pass { "" } else { "  <-- FAIL" },
            f.score.rows_found,
            f.score.rows,
            f.score.rows_extra
        );
        for c in &r.columns {
            total.columns += 1;
            let Some(i) = field(&c.heading) else {
                total.refused += 1;
                println!(
                    "  ? {:<20} {:<9} no such column was read",
                    c.heading, c.source
                );
                continue;
            };
            let ff = &f.fields[i];
            let got = find::name_of(&ff.source);
            let mut bad = vec![];
            let (mut n, mut m) = (0, 0);
            let filled = run::expr(&ff.source).is_some()
                || matches!(ff.source, Source::RunningNumber { .. });
            if filled {
                for (e, k) in &pairs {
                    let Some(w) = r.exam_rows[*e].get(&c.heading) else {
                        continue;
                    };
                    let (w, g) = (norm(w), &made[*k].values[i]);
                    n += 1;
                    if same(&w, g) {
                        m += 1
                    } else if bad.len() < 3 {
                        bad.push(format!("want {} got {}", run::value(&w), run::value(g)));
                    }
                }
            }
            let rate = m as f64 / (n as f64).max(1.0);
            let derived = region.fields[i].derived;
            // 1 right, 0 refused, 2 near, -1 confidently wrong
            let verdict = match (c.source.as_str(), &ff.source) {
                ("formula", Source::Formula(_)) | ("blank", Source::Blank) => 1,
                ("typed", Source::Typed { .. } | Source::Unsure { .. } | Source::Blank) => 1,
                ("typed", _) => -1,
                ("running", Source::RunningNumber { .. }) => 1,
                ("db" | "db+typed" | "formula" | "constant" | "running" | "blank", _) if filled => {
                    if n > 0 && rate >= 0.98 {
                        1
                    } else if n == 0 {
                        0
                    } else if rate >= 0.9 {
                        2
                    } else {
                        -1
                    }
                }
                _ if derived
                    && (f.rowset.is_some() || f.sql.is_some())
                    && matches!(ff.source, Source::Rule(_)) =>
                {
                    1
                }
                _ => 0,
            };
            match verdict {
                1 => total.right += 1,
                2 => total.near += 1,
                -1 => total.wrong += 1,
                _ => total.refused += 1,
            }
            let mark = match verdict {
                1 => ' ',
                2 => '~',
                -1 => 'X',
                _ => '-',
            };
            let rate = if n > 0 {
                format!("{:>5.1}%", rate * 100.0)
            } else {
                "     -".into()
            };
            let best = match &ff.source {
                Source::Unsure { best: Some(e), .. } => {
                    find::describe(e, f.rowset.as_ref().map_or(&[], |r| &r.joins))
                }
                _ => String::new(),
            };
            println!(
                "  {mark} {:<20} {:<9} {:<10} {rate} conf {:.2}  {}",
                c.heading,
                c.source,
                got,
                ff.confidence,
                if verdict == 1 {
                    String::new()
                } else {
                    format!("[{}] {} {}", c.rule, bad.join("; "), best)
                }
            );
            if verbose && verdict == 1 {
                println!("        {}", ff.explain);
            }
        }
    }
    // mistakes
    let cell = |s: &str| -> (String, String, u32) {
        let (sheet, c) = s.rsplit_once('!').unwrap_or((s, ""));
        let letters: String = c.chars().filter(|c| c.is_ascii_alphabetic()).collect();
        (
            sheet.to_string(),
            letters,
            c.chars()
                .filter(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse()
                .unwrap_or(0),
        )
    };
    let mut told: Vec<(&str, &Mistake, bool)> = regions
        .iter()
        .zip(&findings)
        .flat_map(|(r, f)| f.mistakes.iter().map(|m| (r.workbook.as_str(), m, false)))
        .collect();
    let books: HashSet<&str> = regions.iter().map(|r| r.workbook.as_str()).collect();
    let mut kinds: HashMap<String, (usize, usize, usize)> = HashMap::new();
    let (mut hit, mut kind_right, mut n) = (0, 0, 0);
    let mut lost = vec![];
    for p in answers
        .planted
        .iter()
        .filter(|p| books.contains(p.workbook.as_str()))
    {
        n += 1;
        let (ps, pc, pr) = cell(&p.at);
        let row_kind = matches!(p.kind, MistakeKind::ExtraRow | MistakeKind::DoubleRow);
        let mut ok = None;
        for (i, (w, m, _)) in told.iter().enumerate() {
            if *w != p.workbook {
                continue;
            }
            let (ms, mc, mr) = cell(&m.at);
            let same_row_kind = matches!(m.kind, MistakeKind::ExtraRow | MistakeKind::DoubleRow);
            let is = match p.kind {
                MistakeKind::MissingRow => {
                    m.kind == MistakeKind::MissingRow
                        && (key(&[norm(&p.right)]) == key(&[m.expected.clone()])
                            || p.right.as_array().is_some_and(|a| {
                                a.iter()
                                    .any(|x| key(&[norm(x)]) == key(&[m.expected.clone()]))
                            }))
                }
                _ if row_kind => ms == ps && same_row_kind && mr.abs_diff(pr) <= 1,
                _ => ms == ps && mr == pr && (mc == pc || same_row_kind),
            };
            if is && (ok.is_none() || m.kind == p.kind) {
                ok = Some(i);
            }
        }
        let k = kinds.entry(format!("{:?}", p.kind)).or_default();
        k.0 += 1;
        if let Some(i) = ok {
            hit += 1;
            k.1 += 1;
            if told[i].1.kind == p.kind {
                kind_right += 1;
                k.2 += 1;
            }
            told[i].2 = true;
        } else {
            lost.push(format!("{} {} {:?} {}", p.workbook, p.at, p.kind, p.right));
        }
    }
    let asked = told.iter().filter(|t| find::question(t.1)).count();
    let false_alarms: Vec<&(&str, &Mistake, bool)> = told
        .iter()
        .filter(|t| !t.2 && !find::question(t.1))
        .collect();
    println!(
        "\nmistakes: {hit} of {n} found ({kind_right} with the right kind), {} false alarms, {asked} questions",
        false_alarms.len()
    );
    let mut k: Vec<_> = kinds.into_iter().collect();
    k.sort();
    println!(
        "  {}",
        k.iter()
            .map(|(k, v)| format!("{k} {}/{}", v.1, v.0))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let mut fk: HashMap<String, usize> = HashMap::new();
    false_alarms
        .iter()
        .for_each(|t| *fk.entry(format!("{:?}", t.1.kind)).or_default() += 1);
    println!("  false: {fk:?}");
    if verbose {
        lost.iter().take(25).for_each(|l| println!("  lost: {l}"));
        false_alarms.iter().take(25).for_each(|t| {
            println!(
                "  false: {} {} {:?} book {:?} rule {:?}",
                t.0, t.1.at, t.1.kind, t.1.in_book, t.1.expected
            )
        });
    }
    println!(
        "\nTOTAL {company}: columns {}/{} right, {} near, {} refused, {} confident wrong | rows {found_all}/{want_all} +{extra_all}, {rows_pass}/{} reports | mistakes {hit}/{n}, {} false | {seconds:.1} s",
        total.right,
        total.columns,
        total.near,
        total.refused,
        total.wrong,
        reports.len(),
        false_alarms.len(),
    );
    Ok(())
}
