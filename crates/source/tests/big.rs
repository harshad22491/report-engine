//! The copy plan on a big made-up database: 300 tables, some seven million rows, made on the server when
//! the test runs. Needs `SOURCE_TEST_MSSQL` and `SOURCE_TEST_BIG=1`; the database is kept for the next run.
#![cfg(feature = "mssql")]
use chrono::NaiveDate;
use model::{Table, Value};
use source::plan::{copy, plan_copy, Hints, How};
use source::Address;
use std::collections::HashMap;
use tokio_util::compat::TokioAsyncWriteCompatExt;

type Con = tiberius::Client<tokio_util::compat::Compat<tokio::net::TcpStream>>;
async fn con(a: &Address, db: &str) -> Con {
    let mut c = tiberius::Config::new();
    c.host(&a.host);
    c.port(a.port.unwrap_or(1433));
    c.database(db);
    c.trust_cert();
    c.command_timeout(None);
    c.authentication(tiberius::AuthMethod::sql_server(&a.user, &a.password));
    let t = tokio::net::TcpStream::connect(c.get_addr()).await.unwrap();
    tiberius::Client::connect(c, t.compat_write())
        .await
        .unwrap()
}
async fn go(c: &mut Con, sql: &str) {
    c.simple_query(sql)
        .await
        .unwrap()
        .into_results()
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}
async fn one(c: &mut Con, sql: &str) -> i64 {
    c.simple_query(sql)
        .await
        .unwrap()
        .into_row()
        .await
        .unwrap()
        .unwrap()
        .get::<i64, _>(0)
        .unwrap()
}
const DAYS: u32 = 1736; // 2022-01-01 .. 2026-10-02

async fn make(a: &Address) {
    let mut m = con(a, "master").await;
    if one(
        &mut m,
        "SELECT CAST(COUNT(*) AS bigint) FROM sys.databases WHERE name = 'source_big'",
    )
    .await
        == 1
    {
        return;
    }
    go(&mut m, "CREATE DATABASE source_big").await;
    go(&mut m, "ALTER DATABASE source_big SET COMPATIBILITY_LEVEL = 110; ALTER DATABASE source_big SET RECOVERY SIMPLE").await;
    let mut c = con(a, "source_big").await;
    let n = |n: u64| {
        format!("(SELECT TOP ({n}) ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) AS i FROM sys.all_columns a CROSS JOIN sys.all_columns b CROSS JOIN sys.all_columns c) n")
    };
    for q in [
        "CREATE TABLE Pty (PtyCd char(8) NOT NULL PRIMARY KEY, PtyNm varchar(40), City varchar(20))".to_string(),
        format!("INSERT Pty SELECT 'C' + RIGHT('0000' + CAST(i AS varchar(9)), 4), 'Traders ' + CAST(i * 7919 % 100003 AS varchar(9)), 'City' + CAST(i % 40 AS varchar(3)) FROM {}", n(8000)),
        "CREATE TABLE Itm (ItCd char(12) NOT NULL PRIMARY KEY, ItNm varchar(60), Grp char(3), Wt decimal(12,3), Pic varbinary(max))".into(),
        format!("INSERT Itm SELECT 'IT-' + RIGHT('00000' + CAST(i AS varchar(9)), 6), 'Item number ' + CAST(i AS varchar(9)), 'G' + CAST(i % 9 AS char(1)), i % 977 / 7.0, NULL FROM {}", n(120_000)),
        // a year in the key, a date with an index
        "CREATE TABLE OrdHdr (Yr smallint NOT NULL, No int NOT NULL, OrdDt datetime NOT NULL, PtyCd char(8), Rmk varchar(200), Usr char(10), Spare1 varchar(50), Spare2 varchar(50), PRIMARY KEY (Yr, No))".into(),
        format!("INSERT OrdHdr SELECT YEAR(d) - 2000, i, d, 'C' + RIGHT('0000' + CAST(i * 31 % 8000 + 1 AS varchar(9)), 4), 'as usual', 'USER' + CAST(i % 9 AS char(1)), NULL, '' FROM (SELECT i, DATEADD(day, i * {DAYS} / 600000, '20220101') AS d FROM {}) x", n(600_000)),
        "CREATE INDEX ix_dt ON OrdHdr(OrdDt)".into(),
        // lines: no date at all
        "CREATE TABLE OrdLin (Yr smallint NOT NULL, No int NOT NULL, Sr smallint NOT NULL, ItCd char(12), Qty decimal(12,3), Rt money, Amt AS CAST(Qty * Rt AS decimal(18,2)), PRIMARY KEY (Yr, No, Sr))".into(),
        "INSERT OrdLin (Yr, No, Sr, ItCd, Qty, Rt) SELECT h.Yr, h.No, s.s, 'IT-' + RIGHT('00000' + CAST((h.No * 13 + s.s * 977) % 120000 + 1 AS varchar(9)), 6), (h.No + s.s) % 500 / 8.0, h.No % 9000 / 10.0 FROM OrdHdr h CROSS JOIN (VALUES (1),(2),(3)) s(s)".into(),
        // movements: a date without an index, but a number that grows; they point at orders of up to 200 days before
        "CREATE TABLE Dsp (DspId int NOT NULL PRIMARY KEY, DspDt datetime, Yr smallint, No int, Boxes int, Lorry varchar(20))".into(),
        format!("INSERT Dsp SELECT i, x.d, h.Yr, h.No, i % 40 + 1, 'GJ-' + CAST(i * 7 % 9999 AS varchar(9)) FROM (SELECT i, DATEADD(day, i * CAST({DAYS} AS bigint) / 900000 - i % 3, '20220101') AS d, CASE WHEN i * 2 / 3 > i * 7 % 69000 THEN i * 2 / 3 - i * 7 % 69000 ELSE 1 END AS o FROM {}) x JOIN OrdHdr h ON h.No = CASE WHEN x.o < 1 THEN 1 ELSE x.o END", n(900_000)),
        // nothing to do with any report
        "CREATE TABLE SysLg (LgId int NOT NULL PRIMARY KEY, LgDt datetime, Msg varchar(200), Pc varchar(20))".into(),
        format!("INSERT SysLg SELECT i, DATEADD(minute, i * CAST({DAYS} AS bigint) * 1440 / 1500000, '20220101'), 'opened screen ' + CAST(i % 300 AS varchar(9)), 'PC' + CAST(i % 20 AS varchar(9)) FROM {}", n(1_500_000)),
        // big, matters, and no way in but from end to end
        "CREATE TABLE OldMv (MvDt date, ItCd char(12), Qty int, Loc char(6))".into(),
        format!("INSERT OldMv SELECT DATEADD(day, i * 7919 % {DAYS}, '20220101'), 'IT-' + RIGHT('00000' + CAST(i % 120000 + 1 AS varchar(9)), 6), i % 90, 'L' + CAST(i % 30 AS varchar(3)) FROM {}", n(2_000_000)),
    ] {
        go(&mut c, &q).await;
    }
    for i in 0..290u64 {
        let rows = i * i * 37 % 6000 + if i % 11 == 0 { 0 } else { 5 };
        go(&mut c, &format!("CREATE TABLE T{i:03}_Mst (Cd int NOT NULL PRIMARY KEY, Nm varchar(40), Flg char(1), CrDt datetime); INSERT T{i:03}_Mst SELECT i, 'Name {i} ' + CAST(i AS varchar(9)), 'Y', DATEADD(day, i % 900, '20230101') FROM {}", n(rows.max(1)))).await;
    }
    go(&mut c, "EXEC sp_updatestats").await;
}
fn col<'a>(t: &'a Table, n: &str) -> &'a Vec<Value> {
    &t.columns
        .iter()
        .find(|c| c.name == n)
        .unwrap_or_else(|| panic!("{n}"))
        .cells
}

#[test]
fn three_hundred_tables() {
    let (Ok(a), Ok(_)) = (
        std::env::var("SOURCE_TEST_MSSQL"),
        std::env::var("SOURCE_TEST_BIG"),
    ) else {
        return eprintln!("skipped: no SOURCE_TEST_BIG");
    };
    let mut a = Address::parse(&a).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let t = std::time::Instant::now();
    rt.block_on(make(&a));
    eprintln!("made in {:.0} s", t.elapsed().as_secs_f64());
    let mut boss = rt.block_on(con(&a, "source_big"));
    let d = |s: &str| s.parse::<NaiveDate>().unwrap();
    // what a register of three months would hold
    let mut values = Vec::new();
    let rows = rt.block_on(async {
        let q = "SELECT TOP 900 d.No, p.PtyNm, l.ItCd, d.Lorry FROM Dsp d JOIN OrdHdr h ON h.Yr = d.Yr AND h.No = d.No JOIN Pty p ON p.PtyCd = h.PtyCd JOIN OrdLin l ON l.Yr = h.Yr AND l.No = h.No AND l.Sr = 1 WHERE d.DspDt >= '20260701' AND d.DspDt < '20261001' ORDER BY d.DspId % 1009";
        boss.simple_query(q).await.unwrap().into_first_result().await.unwrap()
    });
    for r in &rows {
        values.push(Value::Int(r.get::<i32, _>(0).unwrap() as i64));
        for i in 1..4 {
            values.push(Value::text(r.get::<&str, _>(i).unwrap()));
        }
    }
    let hints = Hints {
        from: Some(d("2026-07-01")),
        to: Some(d("2026-09-30")),
        values,
        budget_bytes: 1 << 30,
    };

    a.database = "source_big".into();
    let mut s = source::open_address(&a).unwrap();
    let cat = s.catalog().unwrap();
    let all: u64 = cat.tables.iter().filter_map(|t| t.rows).sum();
    eprintln!(
        "{} tables, {all} rows, {} MB",
        cat.tables.len(),
        cat.tables.iter().filter_map(|t| t.bytes).sum::<u64>() >> 20
    );
    let reads = "SELECT CAST(SUM(logical_reads) AS bigint) FROM sys.dm_exec_sessions WHERE program_name LIKE 'Report engine%'";
    let before = rt.block_on(one(&mut boss, reads));
    let t = std::time::Instant::now();
    let plan = plan_copy(s.as_mut(), &cat, &hints, &mut |_| true).unwrap();
    eprintln!(
        "planned in {:.1} s, {} MB of pages looked at on the server",
        t.elapsed().as_secs_f64(),
        (rt.block_on(one(&mut boss, reads)) - before) * 8 >> 10
    );
    for x in plan.steps.iter().filter(|s| s.why != "small, copied whole") {
        eprintln!(
            "  {} {:?}\n    rows {} MB {} s {:.1} heavy {} without {:?}\n    {}",
            x.table,
            x.how,
            x.rows,
            x.bytes >> 20,
            x.seconds,
            x.heavy,
            x.left_out,
            x.why
        );
    }
    for x in plan.skipped.iter().filter(|x| x.1 != "it is empty") {
        eprintln!("  not {}: {}", x.0, x.1);
    }
    eprintln!(
        "plan: {} rows, {} MB, {:.1} s",
        plan.rows,
        plan.bytes >> 20,
        plan.seconds
    );
    let how = |n: &str| {
        plan.steps
            .iter()
            .find(|s| s.table == n)
            .map(|s| (&s.how, s.heavy))
    };
    assert!(matches!(how("dbo.OrdHdr"), Some((How::Days { .. }, false))));
    assert!(matches!(
        how("dbo.OrdLin"),
        Some((How::LinesOf { .. }, false))
    ));
    assert!(matches!(how("dbo.Dsp"), Some((How::Keys { .. }, false))));
    assert!(matches!(how("dbo.OldMv"), Some((_, true))));
    assert!(how("dbo.SysLg").is_none());

    let mut last = String::new();
    let c = copy(s.as_mut(), &cat, &plan, &[], &mut |p| {
        last = format!(
            "{} of {}, {:.1} s to go",
            p.done,
            p.of,
            p.left.unwrap_or(0.0)
        );
        true
    })
    .unwrap();
    eprintln!("copied {} rows, {} MB in {:.1} s ({last}); {} rows because others point at them; left: {:?}", c.rows, c.bytes >> 20, c.seconds, c.fetched_later, c.left);
    let t = |n: &str| c.database.tables.iter().find(|t| t.name == n).unwrap();
    assert!(!c.database.tables.iter().any(|t| t.name == "dbo.OldMv"));
    assert!(c
        .left
        .iter()
        .any(|x| x.0 == "dbo.OldMv" && x.1.contains("yes")));

    // every movement of the reports' dates is there
    let inside = col(t("dbo.Dsp"), "DspDt")
        .iter()
        .filter_map(|v| v.as_date())
        .filter(|x| *x >= d("2026-07-01") && *x <= d("2026-09-30"))
        .count();
    let want = rt.block_on(one(
        &mut boss,
        "SELECT COUNT_BIG(*) FROM Dsp WHERE DspDt >= '20260701' AND DspDt < '20261001'",
    ));
    assert_eq!(inside as i64, want);
    // every order they point at, and all lines of every order
    let h = t("dbo.OrdHdr");
    let mut lines: HashMap<(i64, i64), usize> = HashMap::new();
    let num = |v: &Value| v.as_f64().unwrap() as i64;
    for (y, n) in col(h, "Yr").iter().zip(col(h, "No")) {
        assert!(
            lines.insert((num(y), num(n)), 0).is_none(),
            "an order twice"
        );
    }
    let m = t("dbo.Dsp");
    assert!(col(m, "Yr")
        .iter()
        .zip(col(m, "No"))
        .all(|(y, n)| lines.contains_key(&(num(y), num(n)))));
    let l = t("dbo.OrdLin");
    for (y, n) in col(l, "Yr").iter().zip(col(l, "No")) {
        *lines
            .get_mut(&(num(y), num(n)))
            .expect("a line without its order") += 1;
    }
    assert!(
        lines.values().all(|n| *n == 3),
        "an order without all its lines"
    );

    // with a yes the big one comes too
    let c = copy(s.as_mut(), &cat, &plan, &["dbo.OldMv".into()], &mut |_| {
        true
    })
    .unwrap();
    let o = c
        .database
        .tables
        .iter()
        .find(|t| t.name == "dbo.OldMv")
        .unwrap();
    let want = rt.block_on(one(
        &mut boss,
        "SELECT COUNT_BIG(*) FROM OldMv WHERE MvDt >= '20260527' AND MvDt <= '20261015'",
    ));
    assert_eq!(o.rows as i64, want);
    assert!(c.left.is_empty(), "{:?}", c.left);

    // half the memory: fewer months, still in order
    let tight = Hints {
        budget_bytes: 100 << 20,
        ..hints.clone()
    };
    let plan = plan_copy(s.as_mut(), &cat, &tight, &mut |_| true).unwrap();
    let c = copy(s.as_mut(), &cat, &plan, &[], &mut |_| true).unwrap();
    eprintln!(
        "in 100 MB: from {:?}, planned {} MB, copied {} rows, {} MB, left {:?}",
        plan.from,
        plan.bytes >> 20,
        c.rows,
        c.bytes >> 20,
        c.left
    );
    assert!(c.bytes <= 110 << 20);
    // stopping works
    let mut n = 0;
    let r = copy(s.as_mut(), &cat, &plan, &[], &mut |_| {
        n += 1;
        n < 5
    });
    assert!(matches!(r, Err(source::Error::Stopped)));
}
