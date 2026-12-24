//! engine inspect --db X
//! engine find  --db X --books DIR --out result.json [-v]
//! engine run   --result result.json --db X --report R --from 2026-10-01 --to 2026-10-31
//! engine score COMPANY_DIR [-v] [--report WORDS]
//! engine setup|open|ask|where|prove: set up with an analyst, see crates/prove
mod run;
mod score;
use chrono::NaiveDate;
use model::*;
use std::path::Path;

type Res<T> = Result<T, String>;

pub fn load_db(place: &str) -> Res<Database> {
    let mut s = source::open(place).map_err(|e| e.to_string())?;
    s.load_all(&source::Limits::default())
        .map_err(|e| e.to_string())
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
    arg(a, name).ok_or(format!("{name} is missing"))
}
fn day(s: &str) -> Res<NaiveDate> {
    s.parse()
        .map_err(|_| format!("{s} is no date like 2026-10-31"))
}

fn go(a: &[String]) -> Res<()> {
    let verbose = a.iter().any(|x| x == "-v");
    let quiet = |_: &str, _: f32| {};
    if let Some(r) = prove::cli(a) {
        return r;
    }
    match a.first().map(|s| s.as_str()) {
        Some("inspect") => {
            for t in load_db(&need(a, "--db")?)?.tables {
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
        Some("find") => {
            let db = load_db(&need(a, "--db")?)?;
            let regions = load_books(&need(a, "--books")?)?;
            let tell = |s: &str, p: f32| eprintln!("{:>3.0}% {s}", p * 100.0);
            let f = find::find(&db, &regions, &find::Opts { verbose }, &tell);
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
            let db = load_db(&need(a, "--db")?)?;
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
            score::score(Path::new(dir), verbose, arg(a, "--report"), &quiet)?;
        }
        _ => println!(
            "engine inspect|find|run|score; see the first lines of crates/engine/src/main.rs"
        ),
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
