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
    build(name, &(0..240).map(|i| i / 3).collect::<Vec<_>>(), 80)
}
/// The day of each paper; the list ends before the day `until`.
fn build(name: &str, days: &[u64], until: u64) -> World {
    static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let made = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let db =
        std::env::temp_dir().join(format!("prove-{}-{name}-{made}.sqlite", std::process::id()));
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
    for i in 0..days.len() as u64 {
        let (no, d, firm, amt, dead) = (
            format!("P-{}", 1000 + i),
            day(days[i as usize]),
            i * 7 % 12,
            100.0 + (i * 37 % 1000) as f64 + 0.25,
            i % 10 == 9,
        );
        c.execute(
            "INSERT INTO paper VALUES (?1, ?2, ?3, ?4, ?5)",
            (&no, d.to_string(), firm as i64, amt, dead),
        )
        .unwrap();
        if dead || days[i as usize] >= until {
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
    let (d, cut) = split(&mut find::reg::Reg::new(&region));
    let report = Report {
        name: "book".into(),
        region: region.id.clone(),
        more: vec![],
        sheets: false,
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
    (w.report.day, w.report.cut) = split(&mut find::reg::Reg::new(&w.region));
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
    assert_eq!(prove::join::groups(&all)[0].of, [1, 0]);
    let parts = [&all[1], &all[0]];
    let mut v = world("whole");
    v.region = prove::join::together(&parts, false);
    assert_eq!(v.region.rows.len(), w.region.rows.len());
    let p = run(&v, TOML, RIGHT).unwrap();
    assert!(p.done, "{}", p.text);
    let f = prove::join::apart(&p.finding, &parts, None);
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

/// Papers of 90 days, `per` a day, and the lines of the first 76: a few of the last ones typed as later days.
fn mistyped_end(name: &str, per: impl Fn(u64) -> u64) -> World {
    let days: Vec<u64> = (0..90).flat_map(|d| (0..per(d)).map(move |_| d)).collect();
    let mut w = build(name, &days, 76);
    let n = w.region.rows.len();
    for (k, to) in [(3, 76), (9, 79), (14, 82), (22, 78)] {
        date(&mut w, n - k, day(to));
    }
    again(&mut w);
    w
}
#[test]
fn dates_typed_past_the_end_do_not_move_the_end() {
    let sparse = |d: u64| [0, 2, 1, 3, 0, 1, 2][(d * d % 7) as usize];
    let kinds: [(&str, &dyn Fn(u64) -> u64); 3] = [
        ("dense", &|_| 40),
        ("sparse", &sparse),
        ("one", &|d| (d % 7 != 3) as u64),
    ];
    for (name, per) in kinds {
        let w = mistyped_end(name, per);
        let p = run(&w, TOML, RIGHT).unwrap();
        // four wrong dates of eleven kept lines are too many for the column, not for the rows
        assert!(
            p.rows.ok && (p.done || name != "dense"),
            "{name}: {}",
            p.text
        );
        assert!(p.text.contains("ends on 2026-03-1"), "{name}: {}", p.text);
        // a filter less, on all days, on one of four firms, or in the last month alone
        for wrong in [
            RIGHT.replace("dead = 0 AND", ""),
            RIGHT.replace("dead = 0", "(dead = 0 OR dt > '2026-02-20')"),
            RIGHT.replace("dead = 0", "dead = 0 AND firm <> 5"),
        ] {
            let p = run(&w, TOML, &wrong).unwrap();
            assert!(!p.rows.ok, "{name}: {wrong}\n{}", p.text);
        }
    }
}
#[test]
fn a_book_with_a_few_lines_of_many() {
    // the last ten days hold two lines of forty: another rule, not a book that ended
    let days: Vec<u64> = (0..80).flat_map(|d| [d; 40]).collect();
    let mut w = build("few", &days, 80);
    drop_lines(&mut w, |i| i / 40 >= 70 && i % 40 > 2);
    again(&mut w);
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(!p.rows.ok, "{}", p.text);
}
#[test]
fn what_extra_and_missing_rows_share() {
    // one spelling of a word
    let mut w = world("spelt");
    drop_lines(&mut w, |i| i % 29 == 4);
    change(&w, "ALTER TABLE paper ADD COLUMN kind TEXT; UPDATE paper SET kind = CASE WHEN dead = 1 THEN 'Cancel' ELSE 'Sale' END; UPDATE paper SET kind = 'cancel', dead = 0 WHERE (CAST(substr(no, 3) AS INTEGER) - 1000) % 29 = 4");
    let p = run(&w, TOML, &RIGHT.replace("dead = 0", "kind <> 'Cancel'")).unwrap();
    assert!(
        !p.rows.ok && p.text.contains("kind = \"cancel\""),
        "{}",
        p.text
    );
    // lines left out for the way a word is written
    let mut w = world("small");
    change(&w, "ALTER TABLE paper ADD COLUMN kind TEXT; UPDATE paper SET kind = CASE WHEN CAST(substr(no, 3) AS INTEGER) % 17 = 4 THEN 'SALE' ELSE 'Sale' END");
    again(&mut w);
    let p = run(
        &w,
        TOML,
        &RIGHT.replace("dead = 0", "dead = 0 AND kind = 'Sale'"),
    )
    .unwrap();
    assert!(
        !p.rows.ok
            && p.text.contains("leaves out, and they have")
            && p.text.contains("this very spelling"),
        "{}",
        p.text
    );
    // cancelled after they were written down: told, and no reason to refuse
    let w = world("later");
    change(
        &w,
        "UPDATE paper SET dead = 1 WHERE CAST(substr(no, 3) AS INTEGER) % 47 = 3",
    );
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(
        p.rows.ok && p.text.contains("they have paper.dead"),
        "{}",
        p.text
    );
    // forgotten lines hide the lines of a missing filter
    let days: Vec<u64> = (0..1200).map(|i| i / 15).collect();
    let mut w = build("mixed", &days, 80);
    drop_lines(&mut w, |i| i % 71 == 4 || i % 100 == 6);
    change(&w, "ALTER TABLE paper ADD COLUMN state INTEGER; UPDATE paper SET state = CASE (CAST(substr(no, 3) AS INTEGER) - 1000) % 100 WHEN 6 THEN 9 ELSE 1 END");
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(
        !p.rows.ok && p.text.contains("extra rows have paper.state = \"9\""),
        "{}",
        p.text
    );
    let p = run(
        &w,
        TOML,
        &RIGHT.replace("dead = 0", "dead = 0 AND state = 1"),
    )
    .unwrap();
    assert!(p.done, "{}", p.text);
    // a trait two tables away
    let mut w = world("away");
    drop_lines(&mut w, |i| i * 7 % 12 == 5 && i > 40);
    change(&w, "ALTER TABLE paper RENAME COLUMN firm TO firm_id; ALTER TABLE firm ADD COLUMN grp TEXT; UPDATE firm SET grp = CASE id WHEN 5 THEN 'own' ELSE 'other' END; DELETE FROM paper WHERE firm_id = 5 AND CAST(substr(no, 3) AS INTEGER) <= 1040");
    let q = RIGHT
        .replace("firm WHERE", "firm_id WHERE")
        .replace("nm \"FIRM\"", "nm \"FIRM\"");
    let q = q.replace("id = firm_id", "firm.id = firm_id");
    let toml = TOML.replace("FIRM = \"sql\"", "FIRM = \"typed\"");
    let q = q.replace("nm \"FIRM\", ", "");
    let p = run(&w, &toml, &q).unwrap();
    assert!(
        !p.rows.ok && (p.text.contains("firm_id = \"5\"") || p.text.contains("firm.")),
        "{}",
        p.text
    );
    // a join that doubles some
    let w = world("double");
    change(&w, "CREATE TABLE part (no TEXT, n INTEGER); INSERT INTO part SELECT no, 1 FROM paper; INSERT INTO part SELECT no, 2 FROM paper WHERE CAST(substr(no, 3) AS INTEGER) % 25 = 3");
    let p = run(
        &w,
        TOML,
        &RIGHT.replace("WHERE", "JOIN part USING (no) WHERE"),
    )
    .unwrap();
    assert!(
        !p.rows.ok && p.text.contains("second row of the same PAPER"),
        "{}",
        p.text
    );
}
/// `f`: hour of a paper; the list has those from 18:00 on under the next day.
#[test]
fn a_day_that_ends_at_an_hour() {
    let mut w = world("hour");
    change(&w, "ALTER TABLE paper ADD COLUMN tm TEXT; UPDATE paper SET tm = printf('%02d:%02d', 8 + CAST(substr(no, 3) AS INTEGER) * 7 % 13, CAST(substr(no, 3) AS INTEGER) * 11 % 60)");
    for l in 0..w.region.rows.len() {
        let i = paper(&w.region.rows[l]);
        if 8 + (1000 + i) * 7 % 13 >= 18 {
            date(&mut w, l, day(i / 3 + 1));
        }
    }
    again(&mut w);
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(
        p.text
            .contains("under the day after: those with paper.tm from 18:00"),
        "{}",
        p.text
    );
    // nothing on Sundays
    let mut w = world("sunday");
    for l in 0..w.region.rows.len() {
        let d = day(paper(&w.region.rows[l]) / 3);
        if d.format("%a").to_string() == "Sun" {
            date(&mut w, l, d + Days::new(1));
        }
    }
    again(&mut w);
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(
        p.text
            .contains("rows of a Sunday stand under the day after"),
        "{}",
        p.text
    );
}
#[test]
fn a_rule_that_changed_and_changed_back() {
    let mut w = world("back");
    for l in 0..w.region.rows.len() {
        if (64..72).contains(&(paper(&w.region.rows[l]) / 3)) {
            w.region.rows[l].cells[2].value = Value::text("COUNTER");
        }
    }
    let p = run(&w, TOML, RIGHT).unwrap();
    assert_eq!(say(&p, "FIRM"), Say::NotSure);
    assert!(
        p.text
            .contains(&format!("from {} to {} and right again", day(64), day(71))),
        "{}",
        p.text
    );
    assert!(!p.text.contains("COUNTER"));
}
/// The date once per day, the lines below it empty, on some sheets and not on others.
#[test]
fn a_value_written_once() {
    let mut w = world("once");
    let mut had = NaiveDate::MIN;
    for r in &mut w.region.rows {
        let d = r.cells[0].value.as_date().unwrap();
        let sheet = d.format("%b").to_string();
        for c in &mut r.cells {
            c.at = c.at.replace("Sheet", &sheet);
        }
        // the report date itself is known from elsewhere
        r.cells.push(Cell {
            value: Value::Date(d),
            ..Default::default()
        });
        if d == had && sheet != "Feb" {
            r.cells[0].value = Value::Null;
        }
        had = d;
    }
    w.region.fields.push(Field {
        heading: "Day".into(),
        derived: true,
        ..Default::default()
    });
    w.report.day = Some("Day".into());
    let toml = TOML.replace("day = \"DATE\"", "day = \"Day\"") + "Day = \"sql\"\n";
    let q = RIGHT.replace("dt \"DATE\"", "dt \"DATE\", dt \"Day\"");
    let p = run(&w, &toml, &q).unwrap();
    assert!(p.done && p.text.contains("writes it once"), "{}", p.text);
    assert!(!p.finding.mistakes.iter().any(|m| m.heading == "DATE"));
    // another day is wrong all the same
    let p = run(
        &w,
        &toml,
        &q.replace("dt \"DATE\"", "date(dt, '+1 day') \"DATE\""),
    )
    .unwrap();
    assert_eq!(say(&p, "DATE"), Say::NotSure, "{}", p.text);
    // a note that is mostly empty is no such thing
    let p = run(
        &w,
        &toml.replace("typed", "sql"),
        &q.replace("amt \"", "'ok' \"NOTE\", amt \""),
    )
    .unwrap();
    assert_eq!(say(&p, "NOTE"), Say::NotSure, "{}", p.text);
}
#[test]
fn one_month_proves_its_month() {
    let mut w = world("month");
    w.region.rows.retain(|r| paper(r) / 3 < 31);
    for r in &mut w.region.rows {
        r.cells.push(Cell {
            value: Value::Date(day(0)),
            ..Default::default()
        });
    }
    w.region.fields.push(Field {
        heading: "Month".into(),
        derived: true,
        ..Default::default()
    });
    again(&mut w);
    w.report.day = Some("DATE".into());
    w.report.cut = Some(day(23));
    let toml = TOML.to_string() + "Month = \"sql\"\n";
    let q = |m: &str| RIGHT.replace("amt \"", &format!("{m} \"Month\", amt \""));
    let p = run(&w, &toml, &q("date(dt, 'start of month')")).unwrap();
    assert_eq!(say(&p, "Month"), Say::Accepted, "{}", p.text);
    let p = run(&w, &toml, &q("'2026-01-01'")).unwrap();
    assert_eq!(say(&p, "Month"), Say::NotSure, "{}", p.text);
}
#[test]
fn counted_wrong() {
    let mut w = world("count");
    change(&w, "ALTER TABLE paper ADD COLUMN pcs INTEGER; UPDATE paper SET pcs = 40 + CAST(substr(no, 3) AS INTEGER) * 37 % 60");
    for l in 0..w.region.rows.len() {
        let i = paper(&w.region.rows[l]);
        let off = if i % 13 == 5 {
            [2, -3, 5, -1][(i / 13 % 4) as usize]
        } else {
            0
        };
        w.region.rows[l].cells[4].value = Value::Int(40 + ((1000 + i) * 37 % 60) as i64 + off);
    }
    let q = |f: &str| RIGHT.replace("amt \"", &format!("{f} \"NOTE\", amt \""));
    let toml = TOML.replace("\"typed\"", "\"sql\"");
    let p = run(&w, &toml, &q("pcs")).unwrap();
    assert_eq!(say(&p, "NOTE"), Say::NotSure);
    assert!(p.text.contains("look like miscounts"), "{}", p.text);
    let ask = toml.replace(
        "NOTE = \"sql\"",
        "NOTE = { is = \"sql\", ask = \"counted by eye?\" }",
    );
    let p = run(&w, &ask, &q("pcs")).unwrap();
    assert!(p.done && p.text.contains("counted by eye?"), "{}", p.text);
    assert!(
        say(&p, "NOTE") == Say::Waits && waits(&p, "NOTE"),
        "{}",
        p.text
    );
    // always a little less is a rule nearby, whoever vouches for it
    let p = run(
        &w,
        &ask,
        &q("pcs - (CAST(substr(no, 3) AS INTEGER) % 9 = 3) * (1 + amt % 3)"),
    )
    .unwrap();
    assert_eq!(say(&p, "NOTE"), Say::NotSure, "{}", p.text);
}

/// Two dates in the list; the definition says which one the report goes by.
#[test]
fn the_definition_names_the_report_date() {
    let mut w = world("two");
    change(&w, "ALTER TABLE paper ADD COLUMN sent DATE; UPDATE paper SET sent = date(dt, '+' || (CAST(substr(no, 3) AS INTEGER) * 7 % 23) || ' days')");
    for r in &mut w.region.rows {
        let i = paper(r);
        r.cells[4].value = Value::Date(day(i / 3 + (1000 + i) * 7 % 23));
    }
    w.region.fields[4].heading = "SENT".into();
    again(&mut w);
    assert_eq!(w.report.day.as_deref(), Some("DATE"));
    let toml = TOML
        .replace("day = \"DATE\"", "day = \"SENT\"")
        .replace("NOTE = \"typed\"", "SENT = \"sql\"");
    let q = RIGHT
        .replace("amt \"", "sent \"SENT\", amt \"")
        .replace("date(dt) BETWEEN", "date(sent) BETWEEN");
    let p = run(&w, &toml, &q).unwrap();
    assert!(p.done, "{}", p.text);
    assert_eq!(p.finding.sql.as_ref().unwrap().day.as_deref(), Some("SENT"));
    let p = run(&w, &toml, &q.replace("dead = 0 AND", "")).unwrap();
    assert!(!p.rows.ok, "{}", p.text);
    // what was hidden stays hidden
    let p = run(&w, &toml, &q.replace("nm \"", "'?' || nm \"")).unwrap();
    for i in 185..240 {
        assert!(!p.text.contains(&format!("P-{}", 1000 + i)), "{}", p.text);
    }
}

/// One list per site: they are one report, the sheet says which site, and each gets its own rows.
#[test]
fn a_sheet_per_site() {
    let mut w = build("sites", &(0..320).map(|i| i / 4).collect::<Vec<_>>(), 80);
    change(&w, "ALTER TABLE paper ADD COLUMN site TEXT; UPDATE paper SET site = 'site ' || ((CAST(substr(no, 3) AS INTEGER) - 1000) % 4 + 1), dead = 0; UPDATE paper SET firm = CAST(substr(site, 6) AS INTEGER)");
    let q = RIGHT
        .replace("dead = 0 AND ", "")
        .replace("amt \"", "site \"Sheet\", amt \"");
    let c = rusqlite::Connection::open(&w.db).unwrap();
    let mut rows = c
        .prepare(
            "SELECT no, dt, nm, amt, site FROM paper JOIN firm ON firm.id = paper.firm ORDER BY no",
        )
        .unwrap();
    let mut lists: Vec<Region> = vec![];
    for h in 1..=4 {
        let mut r = w.region.clone();
        r.id = format!("B.xlsx / SITE {h} / 1");
        r.fields.retain(|f| !f.derived);
        r.fields
            .iter_mut()
            .zip("ABCDEFGH".chars())
            .for_each(|(f, l)| f.letter = l.into());
        r.rows.clear();
        lists.push(r);
    }
    lists[2].fields[2].heading = "BUYER".into();
    let heads: Vec<String> = lists[0].fields.iter().map(|f| f.heading.clone()).collect();
    let all: Vec<(String, String, String, f64, String)> = rows
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    for (no, d, firm, amt, site) in all {
        let h: usize = site[5..].parse().unwrap();
        let n = lists[h - 1].rows.len() + 4;
        let cells = heads.iter().enumerate().map(|(i, x)| Cell {
            value: match x.as_str() {
                "DATE" => Value::Date(d[..10].parse().unwrap()),
                "FIRM" => Value::text(&firm),
                "AMOUNT" => Value::Num(amt),
                "NOTE" => Value::Null,
                _ => Value::text(&no),
            },
            at: format!("SITE {h}!{}{n}", char::from(b'A' + i as u8)),
            formula: false,
        });
        lists[h - 1].rows.push(Record {
            cells: cells.collect(),
        });
    }
    assert_eq!(heads, ["DATE", "PAPER", "FIRM", "AMOUNT", "NOTE"]);
    let g = prove::join::groups(&lists);
    assert_eq!(
        (g.len(), g[0].of.as_slice(), g[0].sheets),
        (1, [0, 1, 2, 3].as_slice(), true)
    );
    let parts: Vec<&Region> = lists.iter().collect();
    w.region = prove::join::together(&parts, true);
    again(&mut w);
    w.report.sheets = true;
    assert_eq!(w.region.fields.len(), 6);
    assert_eq!(w.region.fields[2].also, ["BUYER"]);
    // without the sheet in the key the sites are mixed up
    let toml = TOML
        .replace("NOTE = \"typed\"", "NOTE = \"typed\"\nSheet = \"sql\"")
        .replace("key = [", "key = [\"Sheet\", ");
    let p = run(&w, &toml, &q).unwrap();
    assert!(p.done, "{}", p.text);
    let f = prove::join::apart(&p.finding, &parts, Some(&p.sheets));
    assert_eq!(f.len(), 4);
    let sql = f[2].sql.as_ref().unwrap();
    assert!(!sql.key.iter().any(|k| k == "Sheet") && sql.columns.iter().any(|c| c.0 == "BUYER"));
    let text = sql
        .text
        .replace(":from", "'2020-01-01'")
        .replace(":to", "'2030-01-01'");
    let n: i64 = c
        .query_row(&format!("SELECT count(*) FROM ({text})"), [], |r| r.get(0))
        .unwrap();
    assert_eq!(n as usize, lists[2].rows.len());
}
/// The list is filed by the day a paper was written down; its own date is another one.
#[test]
fn filed_by_another_date() {
    let mut w = world("filed");
    // a sheet for each month; papers of the last days of a month come in with the next
    change(&w, "ALTER TABLE paper ADD COLUMN came DATE; UPDATE paper SET came = date(dt, '+' || (CAST(substr(no, 3) AS INTEGER) * 7 % 5) || ' days')");
    for r in &mut w.region.rows {
        let i = paper(r);
        let came = day(i / 3 + (1000 + i) * 7 % 5);
        r.cells[4].value = Value::Date(came);
        let m = came.format("%m").to_string();
        r.cells
            .iter_mut()
            .filter(|c| !c.at.is_empty())
            .for_each(|c| c.at = c.at.replacen("Sheet", &format!("M{m} "), 1));
    }
    w.region.fields[4].heading = "CAME".into();
    let (d, _) = split(&mut find::reg::Reg::new(&w.region));
    assert_eq!(d.as_deref(), Some("CAME"));
    let toml = TOML.replace("NOTE = \"typed\"", "CAME = \"sql\"");
    let q = RIGHT.replace("amt \"", "came \"CAME\", amt \"");
    let p = run(&w, &toml, &q).unwrap();
    assert!(
        !p.rows.ok && p.text.contains("day = \"CAME\""),
        "{}",
        p.text
    );
    again(&mut w);
    let toml = toml.replace("day = \"DATE\"", "day = \"CAME\"");
    let p = run(
        &w,
        &toml,
        &q.replace("date(dt) BETWEEN", "date(came) BETWEEN"),
    )
    .unwrap();
    assert!(p.rows.ok, "{}", p.text);
}
/// A column that is one value nearly everywhere passes when the SELECT gives the others too; when nothing
/// ever changes there is a question to ask. And words that change on the dates kept aside.
#[test]
fn one_value_nearly_everywhere() {
    let mut w = world("mostly");
    change(&w, "ALTER TABLE paper ADD COLUMN kind TEXT; ALTER TABLE paper ADD COLUMN zone TEXT; UPDATE paper SET kind = CASE WHEN no IN ('P-1010', 'P-1050', 'P-1100', 'P-1200') THEN 'B7' ELSE 'A1' END, zone = substr('NFA', (CAST(substr(no, 3) AS INTEGER) * 7 % 11) % 3 + 1, 1)");
    for r in &mut w.region.rows {
        let i = paper(r);
        r.cells[4].value = Value::text(match [10, 50, 100, 200].contains(&i) {
            true => "B7",
            false => "A1",
        });
    }
    let toml = TOML.replace("NOTE = \"typed\"", "NOTE = \"sql\"");
    let q = RIGHT.replace("amt \"", "kind \"NOTE\", amt \"");
    let p = run(&w, &toml, &q).unwrap();
    assert_eq!(say(&p, "NOTE"), Say::Accepted, "{}", p.text);
    // the SELECT leaves the others out
    let p = run(&w, &toml, &q.replace("kind \"", "'A1' \"")).unwrap();
    assert_eq!(say(&p, "NOTE"), Say::NotSure, "{}", p.text);
    // nothing to see but one value
    w.region
        .rows
        .iter_mut()
        .for_each(|r| r.cells[4].value = Value::text("A1"));
    let one = q.replace("kind \"", "'A1' \"");
    let p = run(&w, &toml, &one).unwrap();
    assert_eq!(say(&p, "NOTE"), Say::NotSure);
    assert!(
        p.text.contains("cannot tell a rule from a constant"),
        "{}",
        p.text
    );
    let asked = toml.replace(
        "NOTE = \"sql\"",
        "NOTE = { is = \"sql\", ask = \"always?\" }",
    );
    let p = run(&w, &asked, &one).unwrap();
    assert_eq!(say(&p, "NOTE"), Say::Waits, "{}", p.text);
    assert!(p.done && waits(&p, "NOTE"), "{}", p.text);
    // codes up to the cut, words from there on
    let zone = q.replace("kind \"", "zone \"");
    for mixed in [false, true] {
        for r in &mut w.region.rows {
            let i = paper(r);
            let k = ((1000 + i) * 7 % 11 % 3) as usize;
            let k = if mixed && i % 4 == 0 { (k + 1) % 3 } else { k };
            let words = if i / 3 >= 60 {
                ["NEAR", "FAR", "AWAY"]
            } else {
                ["N", "F", "A"]
            };
            r.cells[4].value = Value::text(
                words[if i / 3 >= 60 {
                    k
                } else {
                    ((1000 + i) * 7 % 11 % 3) as usize
                }],
            );
        }
        let p = run(&w, &toml, &zone).unwrap();
        assert!(!p.text.contains("FAR"), "{}", p.text);
        if mixed {
            assert_eq!(say(&p, "NOTE"), Say::NotSure, "{}", p.text);
            continue;
        }
        // nobody has said yet which words to write: not in use, and the new words are there to say yes to
        assert_eq!(say(&p, "NOTE"), Say::Waits, "{}", p.text);
        assert!(p.done && waits(&p, "NOTE"), "{}", p.text);
        assert!(!p.finding.mistakes.iter().any(|m| m.heading == "NOTE"));
        let Source::Unsure {
            best: Some(Expr::Case { when, .. }),
            why,
        } = source(&p, "NOTE")
        else {
            panic!("{:?}", source(&p, "NOTE"));
        };
        let Pred::Cmp { right, .. } = &when[0].0 else {
            panic!()
        };
        assert_eq!(**right, Expr::Const(Value::Date(day(60))));
        let Expr::Map { pairs, .. } = &when[0].1 else {
            panic!()
        };
        let word = |a: &str, b: &str| (Value::text(a), Value::text(b));
        assert_eq!(
            pairs,
            &[word("A", "AWAY"), word("F", "FAR"), word("N", "NEAR")]
        );
        assert!(why.contains("\"F\" became \"FAR\""), "{why}");
    }
}

fn source<'a>(p: &'a Proof, h: &str) -> &'a Source {
    let f = p.finding.fields.iter().find(|f| f.heading == h);
    &f.unwrap().source
}
/// The app may not fill the column before somebody has answered.
fn waits(p: &Proof, h: &str) -> bool {
    let f = p.finding.fields.iter().find(|f| f.heading == h).unwrap();
    matches!(f.source, Source::Unsure { best: Some(_), .. }) && f.confidence < 0.9
}

/// Which papers are called off stands in a list of their states, many for each. A list of other things beside
/// them, just as long, is no reason.
#[test]
fn a_filter_in_a_list_beside() {
    let mut w = world("states");
    change(&w, "ALTER TABLE paper ADD COLUMN obj TEXT; UPDATE paper SET obj = 'OB' || (CAST(substr(no, 3) AS INTEGER) * 7);
        CREATE TABLE state (obj TEXT, stat TEXT, nr INTEGER);
        INSERT INTO state SELECT obj, 'I' || (rowid % 5), 1 FROM paper;
        INSERT INTO state SELECT obj, 'E' || (rowid * 7 % 11), 2 FROM paper;
        INSERT INTO state SELECT obj, 'I1', 3 FROM paper WHERE rowid % 3 = 0");
    // of the papers in the book some thirty were never there: called off
    let off = "CAST(substr(no, 3) AS INTEGER) % 23 = 4";
    change(
        &w,
        &format!("INSERT INTO state SELECT obj, 'X9', 4 FROM paper WHERE {off}"),
    );
    w.region.rows.retain(|r| (1000 + paper(r)) % 23 != 4);
    let right = RIGHT.replace(
        "dead = 0",
        "dead = 0 AND obj NOT IN (SELECT obj FROM state WHERE stat = 'X9')",
    );
    let p = run(&w, TOML, &right).unwrap();
    assert!(p.rows.ok, "{}", p.text);
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(
        !p.rows.ok && p.text.contains("state.stat = \"X9\""),
        "{}",
        p.text
    );
    // the lines are told apart by something that is no number of the document
    let toml = TOML.replace("key = [\"PAPER\"]", "key = [\"DATE\", \"AMOUNT\"]");
    let p = run(&w, &toml, RIGHT).unwrap();
    assert!(
        !p.rows.ok && p.text.contains("state.stat = \"X9\""),
        "{}",
        p.text
    );
    // as many forgotten without a reason
    let mut w = world("states2");
    change(&w, "ALTER TABLE paper ADD COLUMN obj TEXT; UPDATE paper SET obj = 'OB' || (CAST(substr(no, 3) AS INTEGER) * 7);
        CREATE TABLE state (obj TEXT, stat TEXT, nr INTEGER);
        INSERT INTO state SELECT obj, 'I' || (rowid % 5), 1 FROM paper;
        INSERT INTO state SELECT obj, 'E' || (rowid * 7 % 11), 2 FROM paper;
        INSERT INTO state SELECT obj, 'I1', 3 FROM paper WHERE rowid % 3 = 0");
    w.region.rows.retain(|r| (1000 + paper(r)) % 23 != 4);
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(p.rows.ok, "{}", p.text);
}

/// Two in three of the extra rows have no date of a visit, a column with very many values; the others are
/// forgotten lines.
#[test]
fn empty_among_very_many_values() {
    let mut w = world("visit");
    let off = |n: u64| n % 23 == 4;
    change(&w, "ALTER TABLE paper ADD COLUMN visit TEXT; UPDATE paper SET visit = CASE WHEN CAST(substr(no, 3) AS INTEGER) % 23 = 4 THEN NULL ELSE 'v' || (CAST(substr(no, 3) AS INTEGER) * 13) END");
    w.region
        .rows
        .retain(|r| !off(1000 + paper(r)) && (1000 + paper(r)) % 61 != 7);
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(
        !p.rows.ok && p.text.contains("paper.visit empty"),
        "{}",
        p.text
    );
    let right = RIGHT.replace("dead = 0", "dead = 0 AND visit IS NOT NULL");
    let p = run(&w, TOML, &right).unwrap();
    assert!(p.rows.ok, "{}", p.text);
}
/// Days across: a day without a figure is an empty cell of the sheet and no line, so rows without one are no
/// sign of a missing filter. In a plain list they are.
#[test]
fn an_empty_cell_of_a_grid_is_no_line() {
    let mut w = world("grid");
    change(
        &w,
        "UPDATE paper SET amt = NULL WHERE CAST(substr(no, 3) AS INTEGER) % 23 = 4",
    );
    w.region.rows.retain(|r| (1000 + paper(r)) % 23 != 4);
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(!p.rows.ok && p.text.contains("AMOUNT empty"), "{}", p.text);
    w.region.layout = Layout::Cross {
        measures: vec!["AMOUNT".into()],
    };
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(p.rows.ok, "{}", p.text);
}
/// 80 days with 3 papers in two days, and a second date, `DUE`, some days after the first.
fn due(name: &str) -> World {
    let mut w = build(name, &(0..120).map(|i| i * 2 / 3).collect::<Vec<_>>(), 80);
    change(&w, "ALTER TABLE paper ADD COLUMN due DATE; UPDATE paper SET due = date(dt, '+' || (3 + rowid % 4) || ' days'); ALTER TABLE paper ADD COLUMN paid DATE; UPDATE paper SET paid = date(dt, '+' || (40 + rowid % 9) || ' days')");
    for r in &mut w.region.rows {
        let i = paper(r);
        r.cells.push(Cell {
            value: Value::Date(day(i * 2 / 3 + 3 + (i + 1) % 4)),
            ..Default::default()
        });
    }
    w.region.fields.push(Field {
        heading: "DUE".into(),
        ..Default::default()
    });
    w
}
const DUE: &str = "DUE = \"sql\"\n";
fn with_due(e: &str) -> String {
    RIGHT.replace("amt \"", &format!("{e} \"DUE\", amt \""))
}
/// The last lines, every fourth of them, with the year before or the month before.
fn slip(w: &mut World, many: usize) -> Vec<(u64, NaiveDate)> {
    let n = w.region.rows.len();
    let mut out = vec![];
    for k in 0..many {
        let r = &mut w.region.rows[n - 2 - 4 * k];
        let d = r.cells[5].value.as_date().unwrap();
        let d = match k % 2 {
            0 => d - chrono::Months::new(12),
            _ => d - chrono::Months::new(1 + k as u32 / 2),
        };
        r.cells[5].value = Value::Date(d);
        out.push((paper(&w.region.rows[n - 2 - 4 * k]), d));
    }
    out
}
#[test]
fn slips_in_a_short_list_of_dates() {
    let toml = TOML.to_string() + DUE;
    let q = with_due("due");
    let mut w = due("due");
    let which = slip(&mut w, 3);
    let p = run(&w, &toml, &q).unwrap();
    let c = p.columns.iter().find(|c| c.heading == "DUE").unwrap();
    assert!(
        c.kept.all < 35 && c.kept.right * 100 < c.kept.all * 95,
        "{:?}",
        c.kept
    );
    assert_eq!(c.say, Say::Accepted, "{}", p.text);
    // another date of the same paper is what the workbook says: a rule we have not found
    for (i, d) in &which {
        change(
            &w,
            &format!("UPDATE paper SET paid = '{d}' WHERE no = 'P-{}'", 1000 + i),
        );
    }
    let p = run(&w, &toml, &q).unwrap();
    assert_eq!(say(&p, "DUE"), Say::NotSure, "{}", p.text);
    // more than a book has; with a question it waits for the answer
    let mut w = due("due6");
    slip(&mut w, 6);
    let p = run(&w, &toml, &q).unwrap();
    assert_eq!(say(&p, "DUE"), Say::NotSure, "{}", p.text);
    let ask = TOML.to_string() + "DUE = { is = \"sql\", ask = \"which date?\" }\n";
    let p = run(&w, &ask, &q).unwrap();
    assert_eq!(say(&p, "DUE"), Say::Waits, "{}", p.text);
    // but not a rule that is plainly wrong
    let p = run(&w, &ask, &with_due("dt")).unwrap();
    assert_eq!(say(&p, "DUE"), Say::NotSure, "{}", p.text);
}
/// No paper between day 20 and day 30: a rule seen from day 30 on may have begun on day 21.
#[test]
fn the_first_day_of_a_new_rule() {
    let days: Vec<u64> = (0..240).map(|i| i / 3).collect();
    let days: Vec<u64> = days
        .into_iter()
        .map(|d| if d > 20 { d + 9 } else { d })
        .collect();
    let mut w = build("begin", &days, 100);
    for r in &mut w.region.rows {
        if r.cells[0].value.as_date().unwrap() >= day(30) {
            let v = &mut r.cells[3].value;
            *v = Value::Num(find::cell::number(v).unwrap() * 2.0);
        }
    }
    let p = run(&w, TOML, RIGHT).unwrap();
    assert!(
        p.text
            .contains(&format!("The first day it can have begun is {}", day(21))),
        "{}",
        p.text
    );
    let q = RIGHT.replace(
        "amt \"",
        &format!("CASE WHEN dt >= '{}' THEN amt * 2 ELSE amt END \"", day(21)),
    );
    assert_eq!(say(&run(&w, TOML, &q).unwrap(), "AMOUNT"), Say::Accepted);
}
/// Right on 96% of the lines, and what is wrong is always the last line of a firm's six.
#[test]
fn an_accepted_rule_with_a_trait_in_its_misses() {
    let mut w = world("last");
    let odd = |i: u64| i / 6 % 4 == 0 && i % 6 == 4;
    change(
        &w,
        "ALTER TABLE paper ADD COLUMN deed TEXT; UPDATE paper SET deed = 'D' || ((rowid - 1) / 6)",
    );
    for r in &mut w.region.rows {
        let i = paper(r);
        // the sixth paper of some is called off and not in the list
        r.cells[2].value = Value::text(format!("D{}", i / 6));
        if odd(i) && i % 10 != 9 {
            r.cells[3].value = Value::Num(1.0 + i as f64);
        }
    }
    change(&w, "UPDATE paper SET dead = 1 WHERE (rowid - 1) % 6 = 5");
    w.region.rows.retain(|r| paper(r) % 6 != 5);
    let q = RIGHT.replace("nm \"FIRM\"", "deed \"FIRM\"");
    let p = run(&w, TOML, &q).unwrap();
    assert_eq!(say(&p, "AMOUNT"), Say::Accepted, "{}", p.text);
    assert!(
        p.text
            .contains("8 of them are the last line of the same FIRM"),
        "{}",
        p.text
    );
}
/// The workbook rounds halves up. The computer has no exact 10.025: the way the skill names is right.
#[test]
fn halves_of_a_cent() {
    let mut w = world("half");
    for r in &mut w.region.rows {
        let v = &mut r.cells[3].value;
        let thousandths = (find::cell::number(v).unwrap() * 100.0).round() as i64;
        *v = Value::Num(((thousandths + 5) / 10) as f64 / 100.0);
    }
    let q = |e: &str| RIGHT.replace("amt \"", &format!("{e} \""));
    let p = run(&w, TOML, &q("round(amt / 10.0, 2)")).unwrap();
    assert!(p.text.contains("rounding of halves"), "{}", p.text);
    for e in [
        "round(amt / 10.0 + 0.000001, 2)",
        "(CAST(round(amt * 100) AS INTEGER) + 5) / 10 / 100.0",
    ] {
        let p = run(&w, TOML, &q(e)).unwrap();
        assert_eq!(say(&p, "AMOUNT"), Say::Accepted, "{}", p.text);
    }
}
#[test]
fn the_expression_for_each_form_of_a_date() {
    let w = world("forms");
    let forms = [
        ("a", "TEXT", "strftime('%Y%m%d', dt)", "substr"),
        ("b", "INTEGER", "strftime('%Y%m%d', dt) + 0", "substr"),
        ("c", "INTEGER", "strftime('%Y%m%d', dt) - 19000000", "1900"),
        ("d", "TEXT", "strftime('%d/%m/%Y', dt)", "substr"),
        ("e", "TEXT", "strftime('%m/%d/%Y', dt)", "substr"),
        ("f", "TEXT", "strftime('%Y/%m/%d', dt)", "substr"),
        ("g", "TEXT", "dt || ' 00:00:00'", ""),
    ];
    for (c, t, e, _) in forms {
        change(
            &w,
            &format!("ALTER TABLE paper ADD COLUMN {c} {t}; UPDATE paper SET {c} = {e}"),
        );
    }
    let name = w.db.to_string_lossy();
    let db = prove::values::read(&name, &[]).unwrap().0;
    let mut s = source::open(&name).unwrap();
    let found = prove::dates::columns(s.as_mut(), &db);
    assert!(!found.contains_key(&("paper".into(), "dt".into())));
    assert!(!found.contains_key(&("paper".into(), "amt".into())));
    let conn = rusqlite::Connection::open(&w.db).unwrap();
    for (c, _, _, part) in forms {
        let e = found.get(&("paper".to_string(), c.to_string()));
        if part.is_empty() {
            assert!(e.is_none());
            continue;
        }
        let e = e.unwrap_or_else(|| panic!("{c}: {found:?}"));
        assert!(e.contains(part), "{c} {e}");
        let wrong: i64 = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM paper WHERE {e} IS NOT date(dt)"),
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(wrong, 0, "{c} {e}");
    }
}
/// A list by day: `of(day, item)` gives the figure and the state, None: no such line. `book` may change a line
/// of the workbook, or leave it out.
fn daily(
    name: &str,
    items: u64,
    of: impl Fn(u64, u64) -> Option<(i64, &'static str)>,
    book: impl Fn(u64, u64, i64) -> Option<i64>,
) -> World {
    let mut w = build(name, &[0, 1, 2, 3], 80);
    change(
        &w,
        "CREATE TABLE work (dt DATE, item TEXT, qty INTEGER, state TEXT)",
    );
    let c = rusqlite::Connection::open(&w.db).unwrap();
    c.execute_batch("BEGIN").unwrap();
    let mut rows = vec![];
    for d in 0..100 {
        for i in 0..items {
            let Some((qty, state)) = of(d, i) else {
                continue;
            };
            let item = format!("T{:03}", 100 + i);
            c.execute(
                "INSERT INTO work VALUES (?1, ?2, ?3, ?4)",
                (day(d).to_string(), &item, qty, state),
            )
            .unwrap();
            let Some(qty) = book(d, i, qty) else { continue };
            let n = rows.len() + 2;
            let v = [
                Value::Date(day(d)),
                Value::text(&item),
                Value::Int(qty),
                Value::text(state),
            ];
            let cells = v.into_iter().zip(["A", "B", "C", "D"]);
            let cells = cells.map(|(value, a)| Cell {
                value,
                at: format!("Sheet!{a}{n}"),
                formula: false,
            });
            rows.push(Record {
                cells: cells.collect(),
            });
        }
    }
    c.execute_batch("COMMIT").unwrap();
    w.region.fields = ["DATE", "ITEM", "QTY", "STATE"]
        .iter()
        .map(|h| Field {
            heading: h.to_string(),
            ..Default::default()
        })
        .collect();
    w.region.rows = rows;
    again(&mut w);
    w
}
const DAILY: &str = "key = [\"DATE\", \"ITEM\"]\nday = \"DATE\"\n[columns]\nDATE = \"sql\"\nITEM = \"sql\"\nQTY = \"sql\"\nSTATE = \"sql\"\n";
const BY_DAY: &str = "SELECT dt \"DATE\", item \"ITEM\", qty \"QTY\", state \"STATE\" FROM work WHERE date(dt) BETWEEN :from AND :to";
fn qty(d: u64, i: u64) -> i64 {
    (100 + (d * 131 + i * 977) % 7919) as i64
}
/// Two documents stand in the list for eight days each and nobody wrote them down. By lines something ties
/// them, by documents nothing can.
#[test]
fn documents_forgotten_for_days() {
    let live = |d: u64, i: u64| (i / 2..i / 2 + 8).contains(&d);
    let of = |d, i| {
        let state = match i {
            40 | 77 | 5 => "held",
            _ => ["new", "cut", "set", "sent"][(d % 4) as usize],
        };
        live(d, i).then_some((qty(d, i), state))
    };
    let w = daily("papers", 180, of, |_, i, q| {
        (i != 40 && i != 77).then_some(q)
    });
    let p = run(&w, DAILY, BY_DAY).unwrap();
    assert!(p.rows.ok && p.done, "{}", p.text);
    assert!(
        p.text
            .contains("16 of the 16 lines that are missing or too many belong to these 2 ITEM: T140 (8 too many), T177 (8 too many)"),
        "{}",
        p.text
    );
    // documents that a trait sets apart are a filter that is missing
    let of = |d, i| {
        let state = match i {
            _ if i % 17 == 3 => "held",
            _ => ["new", "cut", "set", "sent"][(d % 4) as usize],
        };
        live(d, i).then_some((qty(d, i), state))
    };
    let w = daily("held", 180, of, |_, i, q| (i % 17 != 3).then_some(q));
    let p = run(&w, DAILY, BY_DAY).unwrap();
    assert!(
        !p.rows.ok && p.rows.why.contains("a filter is missing"),
        "{}",
        p.text
    );
    // the columns were right on what was found, and are kept for the day somebody says yes to the rows
    assert!(p.finding.sql.is_none());
    let later = p.waiting.as_ref().unwrap();
    assert!(later.sql.is_some());
    assert!(matches!(later.fields[2].source, Source::Rule(_)));
    assert!(p.text.contains("wait for the rows"), "{}", p.text);
    assert!(!p.done);
    let asked = format!("rows_ask = \"are held ones left out?\"\n{DAILY}");
    assert!(run(&w, &asked, BY_DAY).unwrap().done);
    // a wrong SELECT waits for nobody
    let q = BY_DAY.replace("BETWEEN", "NOT BETWEEN");
    assert!(run(&w, &asked, &q).map_or(true, |p| p.waiting.is_none() && !p.done));
}
/// From some day on the work of one hand is booked under another: slips lie anywhere, this does not.
#[test]
fn codes_that_part_from_the_book() {
    let slip = |d: u64, i: u64| (d * 16 + i) % 211 == 7;
    let of = |d, i| (i != 15 || d >= 78).then_some((qty(d, i), "ok"));
    let w = daily("codes", 16, of, |d, i, q| {
        if d >= 78 && i == 15 || (d * 16 + i) % 307 == 5 {
            None
        } else if d >= 78 && i == 4 {
            Some(q + 300 + d as i64)
        } else if slip(d, i) {
            Some(q + d as i64 * 3 + 1)
        } else {
            Some(q)
        }
    });
    let toml = DAILY.replace("STATE = \"sql\"", "STATE = \"typed\"");
    let p = run(&w, &toml, BY_DAY).unwrap();
    assert!(p.rows.ok, "{}", p.text);
    let c = p.columns.iter().find(|c| c.heading == "QTY").unwrap();
    assert_ne!(c.say, Say::NotSure, "{}", p.text);
    assert!(c.doubt.as_ref().unwrap().contains("T104"), "{}", p.text);
    let q = p.doubts.iter().find(|q| q.heading.is_some()).unwrap();
    assert_eq!((q.by.as_str(), q.from), ("ITEM", Some(day(78))));
    assert_eq!(q.values, [Value::text("T104")]);
    let q = p.doubts.iter().find(|q| q.heading.is_none()).unwrap();
    assert_eq!(q.values, [Value::text("T115")]);
    // no app uses the column before somebody has answered
    let f = p
        .finding
        .fields
        .iter()
        .find(|f| f.heading == "QTY")
        .unwrap();
    assert!(f.confidence < 0.9 && f.explain.contains("ITEM"), "{f:?}");
    // the same slips without it ask nothing
    let w = daily(
        "slips",
        16,
        |d, i| Some((qty(d, i), "ok")),
        |d, i, q| Some(if slip(d, i) { q + d as i64 * 3 + 1 } else { q }),
    );
    let p = run(&w, &toml, BY_DAY).unwrap();
    assert!(p.doubts.is_empty() && p.done, "{}", p.text);
}
