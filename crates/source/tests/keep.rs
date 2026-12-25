//! The copy that definitions are written on, from a made-up library kept in SQLite.
use chrono::{NaiveDate, NaiveTime};
use rusqlite::{types::Value as Lite, Connection};
use source::keep::{keep, Gentle, Held, Want};
use source::Error;
use std::path::{Path, PathBuf};

fn d(s: &str) -> NaiveDate {
    s.parse().unwrap()
}
fn library(name: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("keep-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let place = dir.join("server.sqlite");
    let c = Connection::open(&place).unwrap();
    c.execute_batch(
        "PRAGMA journal_mode=MEMORY; PRAGMA synchronous=OFF;
         CREATE TABLE member (id INTEGER PRIMARY KEY, code TEXT, name TEXT, active BOOLEAN, UserPwd VARCHAR(40), fee DECIMAL(10,2));
         CREATE TABLE loan (id INTEGER PRIMARY KEY, out_on DATE, member INT REFERENCES member(id), earlier INT REFERENCES loan(id));
         CREATE TABLE line (loan INT REFERENCES loan(id), no INT, title TEXT, PRIMARY KEY (loan, no));
         CREATE TABLE visit (id INTEGER PRIMARY KEY, came_at DATETIME, loan INT REFERENCES loan(id));
         CREATE TABLE shelf (id INTEGER PRIMARY KEY, x TEXT);
         CREATE TABLE login (Password VARCHAR(40));
         CREATE INDEX lo ON loan(out_on);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 300)
           INSERT INTO member SELECT i, 'M' || i || '  ', 'Name ' || i, i % 2, 'hush' || i, i / 4.0 FROM n;
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 240000)
           INSERT INTO loan SELECT i, date('2023-01-01', '+' || (i / 200) || ' days'), i % 300 + 1, CASE WHEN i % 500 = 0 THEN i / 3 END FROM n;
         INSERT INTO line SELECT id, k, 'Title ' || (id * k % 977) FROM loan, (SELECT 1 AS k UNION SELECT 2) WHERE k = 1 OR id % 5 = 0;
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 210000)
           INSERT INTO visit SELECT i, datetime('2023-01-01', '+' || (i * 8) || ' minutes'), i FROM n;
         INSERT INTO login VALUES ('hush');",
    )
    .unwrap();
    (dir, place)
}
fn wish() -> Want {
    Want {
        from: d("2026-01-01"),
        today: d("2026-04-15"),
        pause: 0.0,
        ..Want::default()
    }
}
/// `stops`: give up after so many steps.
fn make(place: &Path, out: &Path, want: &Want, mut stops: usize) -> Result<Held, Error> {
    let open = || source::open(&place.to_string_lossy());
    let clock = || NaiveTime::from_hms_opt(12, 0, 0).unwrap();
    let mut s = Gentle::new(&open, &clock, &|_| {}, want)?;
    keep(&mut s, out, want, &mut |_| {
        stops -= 1;
        stops > 0
    })
}
fn rows(p: &Path, q: &str) -> Vec<Vec<Lite>> {
    let c = Connection::open(p).unwrap();
    let mut s = c.prepare(q).unwrap();
    let n = s.column_count();
    let r = s
        .query_map([], |r| (0..n).map(|i| r.get(i)).collect())
        .unwrap();
    r.map(Result::unwrap).collect()
}
const OLD: &str = "SELECT id FROM loan WHERE out_on >= '2025-11-27' AND out_on <= '2026-04-30'";

#[test]
fn copies_the_latest_rows_and_goes_on_where_it_was() {
    let (dir, place) = library("all");
    let out = dir.join("copy.db");
    let held = make(&place, &out, &wish(), usize::MAX).unwrap();
    let same = |a: &str, b: &str| {
        let (a, b) = (rows(&out, a), rows(&place, b));
        assert!(!a.is_empty());
        assert!(a == b, "{} rows, not {}", a.len(), b.len());
    };
    // whole: codes without the spaces at the end, yes-or-no as 1 and 0, no password
    same(
        "SELECT * FROM member ORDER BY id",
        "SELECT id, rtrim(code), name, active, CAST(fee AS REAL) FROM member ORDER BY id",
    );
    // visits have no index on their date, but a key that grows with it
    let first = rows(&out, "SELECT min(id), max(date(came_at)) FROM visit");
    let Lite::Integer(first) = first[0][0] else {
        panic!()
    };
    let late = "SELECT min(id) FROM visit WHERE came_at >= '2025-11-27'";
    let Lite::Integer(late) = rows(&place, late)[0][0] else {
        panic!()
    };
    assert!(first <= late && first > late - 500, "{first} {late}");
    same(
        "SELECT * FROM visit ORDER BY id",
        &format!("SELECT * FROM visit WHERE id >= {first} ORDER BY id"),
    );
    // the window, and the older loans that these point at, also through each other
    let loans = format!("WITH RECURSIVE l(id) AS ({OLD} UNION SELECT loan FROM visit WHERE id >= {first} UNION SELECT earlier FROM loan JOIN l USING (id) WHERE earlier IS NOT NULL)");
    same(
        "SELECT id FROM loan ORDER BY id",
        &format!("{loans} SELECT id FROM l ORDER BY id"),
    );
    same(
        "SELECT * FROM line ORDER BY 1, 2",
        &format!("{loans} SELECT * FROM line WHERE loan IN (SELECT id FROM l) ORDER BY 1, 2"),
    );
    assert!(rows(&out, "SELECT * FROM shelf").is_empty());
    // in the order of the server also when a SELECT asks for none
    for t in ["loan", "line", "visit"] {
        let (a, b) = (
            format!("SELECT * FROM {t}"),
            format!("SELECT * FROM {t} ORDER BY 1, 2"),
        );
        assert!(rows(&out, &a) == rows(&out, &b), "{t}");
    }
    assert_eq!(held.secret, ["member.UserPwd", "login.Password"]);
    let left: Vec<_> = held.left.iter().map(|l| l.0.as_str()).collect();
    assert_eq!(left, ["login"]);
    assert!(
        held.tables.iter().all(|t| t.short.is_none()),
        "{:?}",
        held.tables
    );
    let text = std::fs::read(&out).unwrap();
    assert!(
        !text.windows(4).any(|w| w == b"hush"),
        "a password is in the copy"
    );
    assert!(rows(
        &out,
        "SELECT name FROM sqlite_master WHERE name LIKE '%state%'"
    )
    .is_empty());

    // stopped again and again, it ends with the same rows
    let again = dir.join("again.db");
    let mut times = 0;
    loop {
        match make(&place, &again, &wish(), 9) {
            Ok(_) => break,
            Err(Error::Stopped) => times += 1,
            Err(e) => panic!("{e}"),
        }
        assert!(!again.exists() && times < 100);
    }
    assert!(times > 2, "{times}");
    for t in ["member", "loan", "line", "visit", "shelf"] {
        let q = format!("SELECT * FROM {t} ORDER BY 1, 2");
        assert!(rows(&out, &q) == rows(&again, &q), "{t}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn chosen_tables_limits_and_later_ones() {
    let (dir, place) = library("some");
    let out = dir.join("copy.db");
    let some = |t: &[&str]| Want {
        tables: t.iter().map(|t| t.to_string()).collect(),
        rows: 10_000,
        leave: vec!["Loan.Earlier".into()],
        ..wish()
    };
    let e = make(&place, &out, &some(&["loans"]), usize::MAX).unwrap_err();
    assert!(matches!(e, Error::Unknown(_)), "{e}");
    let held = make(&place, &out, &some(&["LOAN"]), usize::MAX).unwrap();
    assert_eq!(held.leave, ["loan.earlier"]);
    let n = |q: &str| rows(&out, q)[0].clone();
    assert_eq!(
        n("SELECT count(*), max(id) FROM loan")[1],
        Lite::Integer(240_000)
    );
    let short = held.tables[0].short.clone().unwrap_or_default();
    // the newest rows, without a hole
    let (count, first) = (
        n("SELECT count(*) FROM loan"),
        n("SELECT 240001 - min(id) FROM loan"),
    );
    assert_eq!(count, first);
    let Lite::Integer(count_of) = count[0] else {
        panic!()
    };
    assert!(
        short.contains("10,000") && (9_000..=10_000).contains(&count_of),
        "{count_of} {short}"
    );
    // another table joins a finished copy, and the first stays as it is
    let held = make(&place, &out, &some(&["member", "loan"]), usize::MAX).unwrap();
    assert_eq!(held.tables.len(), 2);
    assert_eq!(n("SELECT count(*) FROM member"), [Lite::Integer(300)]);
    assert_eq!(n("SELECT count(*) FROM loan"), count);
    // lines of a table that was there before
    let mut lines = some(&["line"]);
    lines.rows = 1_000_000;
    make(&place, &out, &lines, usize::MAX).unwrap();
    let q = "SELECT count(*) FROM line";
    let here = rows(&out, "SELECT min(id) FROM loan")[0][0].clone();
    let Lite::Integer(here) = here else { panic!() };
    assert_eq!(
        rows(&out, q),
        rows(&place, &format!("{q} WHERE loan >= {here}"))
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn leaves_the_server_alone_in_its_hours() {
    let (dir, place) = library("hours");
    let t = |h| NaiveTime::from_hms_opt(h, 0, 0).unwrap();
    let want = Want {
        hours: vec![(t(22), t(6)), (t(9), t(13))],
        ..wish()
    };
    let asked = std::sync::atomic::AtomicUsize::new(0);
    let open = || {
        asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        source::open(&place.to_string_lossy())
    };
    // the clock is only looked at once here: outside the hours it opens at once
    let s = Gentle::new(
        &open,
        &|| NaiveTime::from_hms_opt(7, 0, 0).unwrap(),
        &|_| {},
        &want,
    );
    assert!(s.is_ok());
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
    std::fs::remove_dir_all(dir).unwrap();
}
