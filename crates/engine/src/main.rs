//! engine inspect --db X
//! engine copy  --db X [--out FILE --all | --table T]: a server's tables, or a copy of it (see copy.rs)
//! engine find  --db X --books DIR --out result.json [--rows N] [--minutes N] [-v]
//!              --rows: read at most N rows of each table; every table cut short is named in a warning
//! engine run   --result result.json --db X --report R --from 2026-10-01 --to 2026-10-31
//! engine run   --result result.json --db X --report R --keys lines.json --to 2026-10-31
//!              for reports whose rows people choose: lines.json is a list of {heading: typed value}, the
//!              engine finds each line's row by them and fills the other columns
//!              (a written SELECT looks for them among the rows of --from to --to)
//! engine score COMPANY_DIR [-v] [--report WORDS] [--result FILE]
//!              --result: mark these findings (`prove --out FILE`) instead of finding them
//! engine setup|open|ask|where|prove: set up with an analyst, see crates/prove
mod copy;
mod run;
mod score;
mod written;
use chrono::NaiveDate;
use model::*;
use std::collections::BTreeSet;
use std::path::Path;

type Res<T> = Result<T, String>;

/// Reads tables of a copy one after another, the largest first, and hands each on. `only`: just these tables,
/// and of large ones just these columns.
fn each_table(
    place: &str,
    only: Option<&(BTreeSet<String>, BTreeSet<String>)>,
    most: usize,
    take: &mut dyn FnMut(Table),
) -> Res<(Vec<String>, Vec<Link>)> {
    let mut s = source::open(place).map_err(|e| e.to_string())?;
    let limits = source::Limits {
        rows: most,
        bytes: 6 << 30,
        seconds: 1200,
        ..Default::default()
    };
    *s.limits() = limits;
    let cat = s.catalog().map_err(|e| e.to_string())?;
    let mut t: Vec<&source::TableInfo> = cat
        .tables
        .iter()
        .filter(|t| !t.view && only.is_none_or(|o| o.0.contains(&t.name)))
        .collect();
    let names = t.iter().map(|t| t.name.clone()).collect();
    t.sort_by_key(|t| std::cmp::Reverse(t.rows.unwrap_or(0) * t.columns.len() as u64));
    for t in t {
        let mut what = source::Read::all(&t.name);
        if let Some((_, columns)) = only.filter(|_| t.rows.is_none_or(|r| r > 50_000)) {
            let c = t.columns.iter().map(|c| c.name.clone());
            what.columns = c.filter(|c| columns.contains(c)).collect();
        }
        let r = s.read(&what).map_err(|e| e.to_string())?;
        if let Some(why) = r.cut {
            eprintln!(
                "WARNING: table {} was cut at the limit of {why}: only its first {} rows are here, so totals \
                 and rows of this table can be wrong or missing.",
                t.name, r.table.rows
            );
        }
        take(r.table);
    }
    Ok((names, cat.links))
}
/// Rows read of one table at most, unless `--rows` says otherwise.
const MOST: usize = 20_000_000;
fn sorted<T>(names: &[String], tables: &mut [T], name: impl Fn(&T) -> &str) {
    tables.sort_by_key(|t| names.iter().position(|n| n == name(t)));
}
pub fn load_db(place: &str, only: Option<&(BTreeSet<String>, BTreeSet<String>)>) -> Res<Database> {
    let mut tables = vec![];
    let (names, declared_links) = each_table(place, only, MOST, &mut |t| tables.push(t))?;
    sorted(&names, &mut tables, |t| &t.name);
    Ok(Database {
        tables,
        declared_links,
    })
}
/// The same, packed as it comes.
pub fn load_store(place: &str, most: Option<usize>) -> Res<find::Store> {
    let mut store = find::Store::default();
    let (names, links) = each_table(place, None, most.unwrap_or(MOST), &mut |t| store.add(t))?;
    sorted(&names, &mut store.tables, |t| &t.name);
    store.declared_links = links;
    Ok(store)
}
pub fn load_books(dir: &str) -> Res<Vec<Region>> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("{dir}: {e}"))?
        .flatten()
        .map(|f| f.path())
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            !n.starts_with("~$")
                && p.extension().is_some_and(|e| {
                    ["xlsx", "xlsm", "xls", "xlsb"]
                        .contains(&e.to_string_lossy().to_lowercase().as_str())
                })
        })
        .collect();
    files.sort();
    let books: Vec<book::Book> = files
        .iter()
        .map(|p| {
            Ok(book::read(
                &p.file_name().unwrap().to_string_lossy(),
                &std::fs::read(p).map_err(|e| e.to_string())?,
            ))
        })
        .collect::<Res<_>>()?;
    for b in &books {
        if let Some(p) = &b.problem {
            eprintln!("{}: {p}", b.name);
        }
    }
    Ok(book::regions(&books))
}
fn arg(a: &[String], name: &str) -> Option<String> {
    a.iter()
        .position(|x| x == name)
        .and_then(|i| a.get(i + 1))
        .cloned()
}
fn need(a: &[String], name: &str) -> Res<String> {
    let v = arg(a, name).ok_or(format!("{name} is missing"))?;
    match v.strip_prefix("env:").filter(|_| name == "--db") {
        // the address holds a password, which a command line would show to everybody
        Some(n) => std::env::var(n).map_err(|_| format!("there is no environment variable {n}")),
        None => Ok(v),
    }
}
fn day(s: &str) -> Res<NaiveDate> {
    s.parse()
        .map_err(|_| format!("{s} is no date like 2026-10-31"))
}

const HELP: &str = "\
engine inspect --db PLACE                      tables and columns
engine find --db PLACE --books DIR --out FILE  find the rules by itself  [--rows N] [--minutes N] [-v]
engine run --result FILE --db PLACE --report R --from D --to D
                                               the lines of a report for these dates, as JSON
                                               [--keys LINES.json] where people choose the rows
engine score COMPANY_DIR                       marks on a practice company  [--report R] [--result FILE] [-v]";

/// A report with a written SELECT.
fn run_written(a: &[String], f: &Finding) -> Res<()> {
    let place = need(a, "--db")?;
    let period = Period {
        from: day(&need(a, "--from")?)?,
        to: day(&need(a, "--to")?)?,
    };
    let by_people = f.sql.as_ref().is_some_and(|s| s.rows_by_people);
    let out = match arg(a, "--keys") {
        Some(k) => {
            let text = std::fs::read(&k).map_err(|e| format!("{k}: {e}"))?;
            let lines: Vec<run::Typed> =
                serde_json::from_slice(&text).map_err(|e| format!("{k}: {e}"))?;
            written::chosen(&place, f, &lines, period)?
        }
        None if by_people => {
            return Err("people choose the rows of this report: give them with --keys".into())
        }
        None => run::json(f, &written::rows(&place, f, period)?),
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?
    );
    Ok(())
}
fn minutes(a: &[String]) -> Res<Option<f64>> {
    arg(a, "--minutes")
        .map(|n| {
            n.parse()
                .map_err(|_| format!("{n} is no number of minutes"))
        })
        .transpose()
}
fn go(a: &[String]) -> Res<()> {
    let verbose = a.iter().any(|x| x == "-v");
    let quiet = |_: &str, _: f32| {};
    if let Some(r) = prove::cli(a) {
        return r;
    }
    match a.first().map(|s| s.as_str()) {
        Some("inspect") => {
            for t in load_db(&need(a, "--db")?, None)?.tables {
                println!(
                    "{} ({} rows): {}",
                    t.name,
                    t.rows,
                    t.columns
                        .iter()
                        .map(|c| format!("{} {:?}", c.name, c.kind))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
        }
        Some("copy") => copy::copy(a)?,
        Some("find") => {
            let most = arg(a, "--rows").map(|n| n.parse().map_err(|_| format!("{n} is no number")));
            let db = load_store(&need(a, "--db")?, most.transpose()?)?;
            let regions = load_books(&need(a, "--books")?)?;
            let tell = |s: &str, p: f32| eprintln!("{:>3.0}% {s}", p * 100.0);
            let opts = find::Opts {
                verbose,
                minutes: minutes(a)?,
            };
            let f = find::find_in(&db, &regions, &opts, &tell);
            for f in &f {
                println!(
                    "\n{}  ({} of {} rows found, {} extra)",
                    f.region, f.score.rows_found, f.score.rows, f.score.rows_extra
                );
                for c in &f.fields {
                    println!(
                        "  {:<24} {:<10} {:.2}  {}",
                        c.heading,
                        find::name_of(&c.source),
                        c.confidence,
                        c.explain
                    );
                }
                println!("  {} mistakes", f.mistakes.len());
            }
            if let Some(out) = arg(a, "--out") {
                std::fs::write(
                    &out,
                    serde_json::to_vec_pretty(&f).map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?;
            }
        }
        Some("run") => {
            let f: Vec<Finding> = serde_json::from_slice(
                &std::fs::read(need(a, "--result")?).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            let r = need(a, "--report")?;
            let f = f
                .iter()
                .find(|f| f.region == r)
                .or_else(|| {
                    f.iter()
                        .find(|f| f.region.to_lowercase().contains(&r.to_lowercase()))
                })
                .ok_or(format!("no report {r}"))?;
            if f.sql.is_some() {
                return run_written(a, f);
            }
            let db = load_db(&need(a, "--db")?, Some(&run::needs(f)))?;
            if let Some(k) = arg(a, "--keys") {
                let lines: Vec<run::Typed> =
                    serde_json::from_slice(&std::fs::read(&k).map_err(|e| format!("{k}: {e}"))?)
                        .map_err(|e| format!("{k}: {e}"))?;
                let to = arg(a, "--to").or(arg(a, "--from"));
                let to =
                    day(&to.ok_or("--to is missing: the report date of lines that give none")?)?;
                let rows = run::chosen(&db, f, &lines, to)?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            let period = Period {
                from: day(&need(a, "--from")?)?,
                to: day(&need(a, "--to")?)?,
            };
            let rows = run::rows(&db, f, period, None)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&run::json(f, &rows)).map_err(|e| e.to_string())?
            );
        }
        Some("score") => {
            let dir = a.get(1).ok_or("which company folder?")?;
            let given = arg(a, "--result");
            let opts = find::Opts {
                verbose,
                minutes: minutes(a)?,
            };
            score::score(Path::new(dir), &opts, arg(a, "--report"), given, &quiet)?;
        }
        None | Some("help" | "--help" | "-h") => {
            println!("{HELP}\n{}\n\n{}", copy::HELP, prove::HELP)
        }
        Some(x) => {
            return Err(format!(
                "no command {x}\n\n{HELP}\n{}\n\n{}",
                copy::HELP,
                prove::HELP
            ))
        }
    }
    Ok(())
}
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = go(&a) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
