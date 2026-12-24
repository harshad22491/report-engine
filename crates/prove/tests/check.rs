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
        more: vec![],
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
    ask(w, toml, sql, 3)
}
fn ask(w: &World, toml: &str, sql: &str, examples: usize) -> Result<Proof, String> {
    let mut s = source::open(&w.db.to_string_lossy()).unwrap();
    check(
        s.as_mut(),
        &w.region,
        &w.report,
        &def(toml, sql),
        &mut Mask::off(),
        examples,
        &|| {
            let db = prove::values::read(&w.db.to_string_lossy(), &[]).ok()?.0;
            Some(prove::values::Values::new(&db))
        },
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

/// Lines of the list whose place in the database is one of `i`.
fn drop_lines(w: &mut World, gone: impl Fn(u64) -> bool) -> usize {
    let n = w.region.rows.len();
    w.region.rows.retain(|r| !gone(paper(r)));
    n - w.region.rows.len()
}
fn paper(r: &Record) -> u64 {
    find::cell::show(&r.cells[1].value)[2..]
        .parse::<u64>()
        .unwrap()
        - 1000
}
fn change(w: &World, sql: &str) {
    let c = rusqlite::Connection::open(&w.db).unwrap();
    c.execute_batch(sql).unwrap();
}
fn again(w: &mut World) {
    (w.report.day, w.report.cut) = split(&find::reg::Reg::new(&w.region));
}
fn date(w: &mut World, line: usize, d: NaiveDate) {
    w.region.rows[line].cells[0].value = Value::Date(d);
}
fn kinds(p: &Proof, k: MistakeKind) -> usize {
    p.finding.mistakes.iter().filter(|m| m.kind == k).count()
}

#[test]
fn mistyped_dates_do_not_stretch_the_range() {
    let mut w = world("odd");
    date(&mut w, 20, day(6 + 365));
    date(&mut w, 100, day(37 + 61));
    date(&mut w, 150, day(55 - 31));
    again(&mut w);
    assert_eq!(w.report.cut, Some(day(60)));
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(p.rows.ok, "{}", p.text);
    assert!(
        p.text.contains("for 2026-01-01 to 2026-03-21"),
        "{}",
        p.text
    );
    let days = |p: &Proof| {
        let m = p.finding.mistakes.iter();
        m.filter(|m| m.heading == "DATE").count()
    };
    assert_eq!(days(&p), 3, "{:?}", p.finding.mistakes);
    let p = run(&w, TOML, &RIGHT.replace("dead = 0 AND", "")).unwrap();
    assert!(!p.rows.ok, "{}", p.text);
}
#[test]
fn dates_the_book_does_not_cover() {
    // a month left out, and a last day with one line of three
    let mut w = world("gap");
    drop_lines(&mut w, |i| (75..120).contains(&i) || i > 237);
    again(&mut w);
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(p.done, "{}", p.text);
    assert!(p.text.contains("2026-01-26 to 2026-02-09"), "{}", p.text);
    assert!(p.rows.not_covered > 30);
    let p = run(&w, TOML, &RIGHT.replace("dead = 0 AND", "")).unwrap();
    assert!(!p.rows.ok && !p.done, "{}", p.text);
    // every fifth day missing is no gap: the SELECT lacks a filter on the day
    let mut w = world("days");
    drop_lines(&mut w, |i| i / 3 % 5 == 4);
    again(&mut w);
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(!p.rows.ok, "{}", p.text);
}
#[test]
fn few_forgotten_lines_pass_but_not_with_a_trait() {
    let gone = |i: u64| i % 29 == 4;
    let mut w = world("forgot");
    let n = drop_lines(&mut w, gone);
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(p.done && p.text.contains("forgotten lines"), "{}", p.text);
    assert_eq!(kinds(&p, MistakeKind::MissingRow), n);
    // the same few, but the database says why
    change(&w, "ALTER TABLE paper ADD COLUMN kind TEXT; UPDATE paper SET kind = 'N'; UPDATE paper SET kind = 'X' WHERE (CAST(substr(no, 3) AS INTEGER) - 1000) % 29 = 4");
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(!p.rows.ok && !p.done, "{}", p.text);
    assert!(p.text.contains("kind = \"X\""), "{}", p.text);
    assert!(p.finding.sql.is_none() && !p.text.contains("settled"));
    // with the filter it is right
    let p = run(
        &w,
        TOML,
        &RIGHT.replace("dead = 0", "dead = 0 AND kind <> 'X'"),
    )
    .unwrap();
    assert!(p.done, "{}", p.text);
    // a date that is filled in on those lines alone
    change(&w, "ALTER TABLE paper ADD COLUMN back TEXT; UPDATE paper SET back = date(dt, '+1 day') WHERE kind = 'X'; UPDATE paper SET kind = 'N'");
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(!p.rows.ok && p.text.contains("back filled"), "{}", p.text);
    // only on the dates kept aside: refused, and not told which
    let mut w = world("late");
    drop_lines(&mut w, |i| i > 180 && gone(i));
    change(&w, "ALTER TABLE paper ADD COLUMN kind TEXT; UPDATE paper SET kind = 'N'; UPDATE paper SET kind = 'X' WHERE CAST(substr(no, 3) AS INTEGER) > 1180 AND (CAST(substr(no, 3) AS INTEGER) - 1000) % 29 = 4");
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(!p.rows.ok && !p.text.contains("kind"), "{}", p.text);
}
#[test]
fn leading_zeros() {
    let mut w = world("zeros");
    change(&w, "UPDATE paper SET no = '0' || substr(no, 3)");
    for r in &mut w.region.rows {
        r.cells[1].value = Value::Int(1000 + paper(r) as i64);
    }
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(p.done && p.text.contains("leading zeros"), "{}", p.text);
    // 01005 and 1005 are two papers
    change(&w, "INSERT INTO paper SELECT substr(no, 2), dt, firm, amt + 3, 0 FROM paper WHERE no IN ('01005', '01050', '01093')");
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(!p.done, "{}", p.text);
    assert_eq!(say(&p, "PAPER"), Say::NotSure);
}
#[test]
fn slips_on_the_kept_dates() {
    let line = |w: &World, i: u64| w.region.rows.iter().position(|r| paper(r) == i).unwrap();
    let put = |w: &mut World, i: u64, f: &dyn Fn(f64) -> f64| {
        let l = line(w, i);
        let v = &mut w.region.rows[l].cells[3].value;
        *v = Value::Num(f(find::cell::number(v).unwrap()));
    };
    let above = |w: &World, i: u64| {
        find::cell::number(&w.region.rows[line(w, i) - 1].cells[3].value).unwrap()
    };
    // three of 54 are wrong in the workbook, each in another way
    let mut w = world("slips");
    put(&mut w, 185, &|x| x * 100.0);
    put(&mut w, 200, &|x| x / 10.0);
    let up = above(&w, 222);
    put(&mut w, 222, &|_| up);
    let p = run(&w, TOML, RIGHT).unwrap();
    assert_eq!(say(&p, "AMOUNT"), Say::Accepted, "{}", p.text);
    assert!(p.text.contains("look like typing slips"), "{}", p.text);
    // near by: the same step, a small step, lines in a row, another figure
    let near: [(&str, [(u64, f64, f64); 3]); 4] = [
        (
            "same",
            [(185, 1.0, 50.0), (200, 1.0, 50.0), (222, 1.0, 50.0)],
        ),
        (
            "small",
            [(185, 1.0, 1.0), (200, 1.0, -2.0), (222, 1.0, 3.0)],
        ),
        (
            "row",
            [(200, 100.0, 0.0), (201, 0.1, 0.0), (202, 10.0, 0.0)],
        ),
        (
            "else",
            [(185, 1.1, 0.0), (200, 0.93, 0.0), (222, 1.31, 0.0)],
        ),
    ];
    for (name, how) in near {
        let mut w = world(name);
        for (i, by, plus) in how {
            put(&mut w, i, &|x| x * by + plus);
        }
        let p = run(&w, TOML, RIGHT).unwrap();
        assert_eq!(say(&p, "AMOUNT"), Say::NotSure, "{name} {}", p.text);
        assert!(p.text.contains("do not look like typing slips"), "{name}");
    }
}
/// Without examples nothing may pass that is refused with them.
#[test]
fn equal_steps_are_seen_without_examples() {
    let w = world("quiet");
    let q = RIGHT.replace(
        "amt \"",
        "amt - (CAST(substr(no, 3) AS INTEGER) % 25 = 3) \"",
    );
    for n in [0, 3] {
        let p = ask(&w, TOML, &q, n).unwrap();
        assert_eq!(say(&p, "AMOUNT"), Say::NotSure, "{n} {}", p.text);
    }
}
#[test]
fn one_definition_for_several_lists() {
    let w = world("parts");
    let (mut a, mut b) = (w.region.clone(), w.region.clone());
    a.rows
        .retain(|r| r.cells[0].value.as_date().unwrap() < day(31));
    b.rows
        .retain(|r| r.cells[0].value.as_date().unwrap() >= day(31));
    b.id = "Book.xlsx / Next / 1".into();
    for r in &mut b.rows {
        r.cells
            .iter_mut()
            .for_each(|c| c.at = c.at.replace("Sheet", "Next"));
        // other order of the columns
        r.cells.swap(2, 3);
    }
    b.fields.swap(2, 3);
    b.fields[3].heading = "Firm.".into();
    let l = b.rows.len() - 40;
    b.rows[l].cells[2].value = Value::Num(7.0);
    // the later list comes first in the workbook
    let all = [b.clone(), a.clone()];
    assert_eq!(prove::join::groups(&all), [[1, 0]]);
    let parts = [&all[1], &all[0]];
    let mut v = world("whole");
    v.region = prove::join::together(&parts);
    assert_eq!(v.region.rows.len(), w.region.rows.len());
    let p = run(&v, TOML, RIGHT).unwrap();
    assert!(p.done, "{}", p.text);
    let f = prove::join::apart(&p.finding, &parts);
    assert_eq!(
        (f[0].region.as_str(), f[1].region.as_str()),
        (a.id.as_str(), b.id.as_str())
    );
    assert_eq!((f[0].mistakes.len(), f[1].mistakes.len()), (1, 1));
    assert!(f[1].mistakes[0].at.starts_with("Next!"));
    assert_eq!(f[1].fields[3].heading, "Firm.");
    let sql = f[1].sql.as_ref().unwrap();
    assert!(sql
        .columns
        .iter()
        .any(|c| c == &("Firm.".to_string(), "FIRM".to_string())));
    // two branches with the same dates are two reports
    assert_eq!(prove::join::groups(&[a.clone(), a]).len(), 2);
}
