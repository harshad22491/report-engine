//! A database and a list made on the spot; right, wrong and cheating definitions.
use chrono::{Days, NaiveDate};
use model::*;
use prove::def::{parse, Def};
use prove::mask::Mask;
use prove::prove::{check, Proof, Say};
use prove::work::{split, Report};

fn day(i: u64) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, 1).unwrap() + Days::new(i)
}
struct World {
    db: std::path::PathBuf,
    region: Region,
    report: Report,
}
impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.db);
    }
}
/// 80 days with 3 papers each; every tenth is cancelled and not in the list.
fn world(name: &str) -> World {
    let db = std::env::temp_dir().join(format!("prove-{}-{name}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&db);
    let c = rusqlite::Connection::open(&db).unwrap();
    c.execute_batch("CREATE TABLE firm (id INTEGER PRIMARY KEY, nm TEXT); CREATE TABLE paper (no TEXT, dt DATE, firm INTEGER, amt DECIMAL(10,2), dead INTEGER)").unwrap();
    for i in 0..12 {
        c.execute(
            "INSERT INTO firm VALUES (?1, ?2)",
            (i, format!("Firm {}", char::from(b'A' + i as u8))),
        )
        .unwrap();
    }
    let mut rows = vec![];
    for i in 0..240u64 {
        let (no, d, firm, amt, dead) = (
            format!("P-{}", 1000 + i),
            day(i / 3),
            i * 7 % 12,
            100.0 + (i * 37 % 1000) as f64 + 0.25,
            i % 10 == 9,
        );
        c.execute(
            "INSERT INTO paper VALUES (?1, ?2, ?3, ?4, ?5)",
            (&no, d.to_string(), firm as i64, amt, dead),
        )
        .unwrap();
        if dead {
            continue;
        }
        let mut v = vec![
            Value::Date(d),
            Value::text(&no),
            Value::text(format!("FIRM {}", char::from(b'A' + firm as u8))),
            Value::Num(amt),
            Value::text(["ok", "late", "", "call"][(i * i % 11 % 4) as usize]),
        ];
        if i == 30 {
            v[3] = Value::Num(amt * 100.0);
        }
        let at = |k: usize| format!("Sheet!{}{}", char::from(b'A' + k as u8), i + 2);
        rows.push(Record {
            cells: v
                .into_iter()
                .enumerate()
                .map(|(k, value)| Cell {
                    value,
                    at: at(k),
                    formula: false,
                })
                .collect(),
        });
    }
    let region = Region {
        id: "Book.xlsx / Sheet / 1".into(),
        workbook: "Book.xlsx".into(),
        fields: ["DATE", "PAPER", "FIRM", "AMOUNT", "NOTE"]
            .iter()
            .map(|h| Field {
                heading: h.to_string(),
                ..Default::default()
            })
            .collect(),
        rows,
        ..Default::default()
    };
    let (d, cut) = split(&find::reg::Reg::new(&region));
    let report = Report {
        name: "book".into(),
        region: region.id.clone(),
        day: d,
        cut,
    };
    World { db, region, report }
}
const TOML: &str = "key = [\"PAPER\"]\nday = \"DATE\"\n[columns]\nDATE = \"sql\"\nPAPER = \"sql\"\nFIRM = \"sql\"\nAMOUNT = \"sql\"\nNOTE = \"typed\"\n";
const RIGHT: &str = "SELECT dt \"DATE\", no \"PAPER\", nm \"FIRM\", amt \"AMOUNT\" FROM paper JOIN firm ON id = firm WHERE dead = 0 AND date(dt) BETWEEN :from AND :to";

fn def(toml: &str, sql: &str) -> Def {
    let mut d = parse(toml, &Mask::off()).unwrap();
    d.sql = sql.into();
    d.shown = sql.into();
    d
}
fn run(w: &World, toml: &str, sql: &str) -> Result<Proof, String> {
    let mut s = source::open(&w.db.to_string_lossy()).unwrap();
    check(
        s.as_mut(),
        &w.region,
        &w.report,
        &def(toml, sql),
        &mut Mask::off(),
        3,
    )
}
fn say(p: &Proof, h: &str) -> Say {
    p.columns.iter().find(|c| c.heading == h).unwrap().say
}

#[test]
fn right_one() {
    let w = world("right");
    assert_eq!(w.report.cut, Some(day(60)));
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(p.done && p.rows.ok, "{}", p.text);
    let f = &p.finding;
    assert_eq!(f.sql.as_ref().unwrap().key, ["PAPER"]);
    assert!(
        matches!(&f.fields[2].source, Source::Rule(Expr::Col { alias, .. }) if alias == WrittenSql::ALIAS)
    );
    assert_eq!(f.mistakes.len(), 1);
    assert_eq!(f.mistakes[0].kind, MistakeKind::DecimalPoint);
    assert_eq!(f.mistakes[0].at, "Sheet!D32");
}
#[test]
fn wrong_filter_and_wrong_column() {
    let w = world("filter");
    let p = run(&w, TOML, &RIGHT.replace("dead = 0 AND", "")).unwrap();
    assert!(!p.rows.ok && p.finding.sql.is_none(), "{}", p.text);
    let p = run(&w, TOML, &RIGHT.replace("amt \"", "amt / 10 \"")).unwrap();
    assert!(p.rows.ok);
    assert_eq!(say(&p, "AMOUNT"), Say::NotSure);
    assert!(p.text.contains("workbook = SELECT x 10"), "{}", p.text);
}
#[test]
fn rule_that_ends_before_the_kept_dates() {
    let w = world("ends");
    let q = RIGHT.replace(
        "nm \"",
        &format!("CASE WHEN dt < '{}' THEN nm ELSE 'Firm A' END \"", day(60)),
    );
    let p = run(&w, TOML, &q).unwrap();
    assert_eq!(say(&p, "FIRM"), Say::NotSure);
    // and nothing is told about those dates but how much
    assert!(
        !p.text.contains(&day(60).to_string()) && !p.text.contains("FIRM: "),
        "{}",
        p.text
    );
}
#[test]
fn hidden_lines_never_show() {
    let w = world("hidden");
    // everything is wrong, everywhere
    let q = RIGHT
        .replace("nm \"", "'?' || nm \"")
        .replace("amt \"", "amt + 1 \"")
        .replace("dead = 0", "dead = 1");
    let p = run(&w, TOML, &q).unwrap();
    for i in 180..240 {
        assert!(!p.text.contains(&format!("P-{}", 1000 + i)), "{}", p.text);
    }
}
#[test]
fn exceptions_are_no_rule() {
    let w = world("list");
    let q = RIGHT.replace(
        "amt \"",
        "CASE WHEN no = 'P-1030' THEN amt * 10 ELSE amt END \"",
    );
    let p = run(&w, TOML, &q).unwrap();
    assert!(p.text.contains("names single lines"), "{}", p.text);
    assert_eq!(say(&p, "AMOUNT"), Say::NotSure);
}
#[test]
fn must_not_lean_on_the_period() {
    let w = world("period");
    let q = "SELECT dt \"DATE\", no \"PAPER\", nm \"FIRM\", (SELECT sum(amt) FROM paper q WHERE date(q.dt) BETWEEN :from AND p.dt) \"AMOUNT\" FROM paper p JOIN firm ON id = p.firm WHERE dead = 0 AND date(dt) BETWEEN :from AND :to";
    let p = run(&w, TOML, q).unwrap();
    assert!(!p.rows.ok && p.text.contains("one day alone"), "{}", p.text);
}
#[test]
fn guard_and_missing_columns() {
    let w = world("guard");
    assert!(run(&w, TOML, "DELETE FROM paper").is_err_and(|e| e.contains("refused")));
    assert!(run(&w, TOML, &RIGHT.replace("\"FIRM\"", "\"F\"")).is_err_and(|e| e.contains("FIRM")));
    assert!(run(&w, &TOML.replace("NOTE", "NOTES"), RIGHT).is_err_and(|e| e.contains("no heading")));
}
#[test]
fn a_typed_column_called_a_rule() {
    let w = world("typed");
    let p = run(
        &w,
        &TOML.replace("\"typed\"", "\"sql\""),
        &RIGHT.replace(
            ", amt \"",
            ", CASE firm % 3 WHEN 0 THEN 'ok' ELSE 'late' END \"NOTE\", amt \"",
        ),
    )
    .unwrap();
    assert_eq!(say(&p, "NOTE"), Say::NotSure, "{}", p.text);
}

/// Two lines whose numbers were typed so that each points at the other's row, and one comment.
#[test]
fn crossed_keys() {
    let mut w = world("crossed");
    let no = |w: &World, i: usize| w.region.rows[i].cells[1].value.clone();
    let (a, b) = (no(&w, 12), no(&w, 40));
    w.region.rows[12].cells[1].value = b;
    w.region.rows[40].cells[1].value = a;
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(p.rows.ok, "{}", p.text);
    let wrong: Vec<&str> = p
        .finding
        .mistakes
        .iter()
        .map(|m| m.heading.as_str())
        .collect();
    assert_eq!(
        wrong.iter().filter(|h| **h == "PAPER").count(),
        2,
        "{wrong:?}"
    );
    assert_eq!(wrong.len(), 3, "{wrong:?}");
}
/// Right on 95 of 100, and one too little on all the others: a rule nearby, not slips of people.
#[test]
fn the_same_step_again_and_again() {
    let w = world("step");
    let q = RIGHT.replace(
        "amt \"",
        "amt - (CAST(substr(no, 3) AS INTEGER) % 25 = 3) \"",
    );
    let p = run(&w, TOML, &q).unwrap();
    assert!(p.text.contains("workbook = SELECT +1"), "{}", p.text);
    assert_eq!(say(&p, "AMOUNT"), Say::NotSure);
}
