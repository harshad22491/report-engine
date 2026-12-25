//! Against a real SQL Server. Set `SOURCE_TEST_MSSQL=mssql://sa:password@127.0.0.1:14332/master?trust=yes`
//! (a throwaway server: the test makes a database `source_test` and a login). Skipped when unset.
//! With the feature `odbc` and `SOURCE_TEST_DRIVER=ODBC Driver 17 for SQL Server` all again through that driver.
//! For a server that only knows TLS 1.0 (`network.tlsprotocols = 1.0`) add `&encrypt=no` to the address: the
//! driver then has to find the old encryption, and say so.
#![cfg(feature = "mssql")]
mod made;
use chrono::NaiveDate;
use model::{Kind, Value};
use source::{Access, Address, Error, Filter, Limits, Read};
use tokio_util::compat::TokioAsyncWriteCompatExt;

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}
fn admin() -> Option<Address> {
    Some(Address::parse(&std::env::var("SOURCE_TEST_MSSQL").ok()?).unwrap())
}
type Con = tiberius::Client<tokio_util::compat::Compat<tokio::net::TcpStream>>;
async fn con(a: &Address, db: &str) -> Con {
    let mut c = tiberius::Config::new();
    c.host(&a.host);
    c.port(a.port.unwrap_or(1433));
    c.database(db);
    c.trust_cert();
    if a.options.get("encrypt").is_some_and(|v| v == "no") {
        c.encryption(tiberius::EncryptionLevel::NotSupported);
    }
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
        .unwrap();
}
fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn reads_everything_and_changes_nothing() {
    let Some(a) = admin() else {
        return eprintln!("skipped: no SOURCE_TEST_MSSQL");
    };
    let rt = rt();
    let secret = made::secret();
    let mut boss = rt.block_on(async {
        let mut c = con(&a, "master").await;
        go(&mut c, "IF DB_ID('source_test') IS NOT NULL BEGIN ALTER DATABASE source_test SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE source_test END").await;
        go(&mut c, "CREATE DATABASE source_test").await;
        go(&mut c, "ALTER DATABASE source_test SET COMPATIBILITY_LEVEL = 110").await;
        go(&mut c, "IF SUSER_ID('source_reader') IS NOT NULL DROP LOGIN source_reader").await;
        go(&mut c, &format!("CREATE LOGIN source_reader WITH PASSWORD = '{secret}'")).await;
        let mut c = con(&a, "source_test").await;
        go(&mut c, "CREATE USER source_reader FOR LOGIN source_reader; ALTER ROLE db_datareader ADD MEMBER source_reader; GRANT SHOWPLAN, VIEW DATABASE STATE TO source_reader").await;
        go(&mut c, "CREATE TYPE dbo.Code FROM varchar(6) NOT NULL").await;
        go(&mut c, "CREATE SCHEMA stock").await;
        go(&mut c, "CREATE TABLE dbo.Party (Code char(5) NOT NULL PRIMARY KEY, Name nvarchar(40), Act bit, Grp dbo.Code)").await;
        go(&mut c, "CREATE TABLE stock.[Order Hdr] (Yr smallint, No int, Dt datetime, Sm smalldatetime, D2 datetime2(7), Dy date, Tm time(0), [Off] datetimeoffset(0), \
             Party char(5) REFERENCES dbo.Party(Code), Wt decimal(18,3), Big numeric(30,10), Whole numeric(9,0), Amt money, Fl float, Rl real, Id uniqueidentifier, Txt text, Nx nvarchar(max), \
             X xml, Pic varbinary(max), Rv rowversion, [odd ]] name] int, CONSTRAINT pk PRIMARY KEY (Yr, No))").await;
        go(&mut c, "CREATE INDEX ix_dt ON stock.[Order Hdr](Dt, Party)").await;
        go(&mut c, "INSERT dbo.Party VALUES ('P1','One',1,'a'),('P2',N'Zoë ₹',0,'b')").await;
        go(&mut c, "INSERT stock.[Order Hdr] (Yr,No,Dt,Sm,D2,Dy,Tm,[Off],Party,Wt,Big,Whole,Amt,Fl,Rl,Id,Txt,Nx,X,Pic,[odd ]] name]) VALUES \
             (26,1,'2026-07-01T00:00:00','2026-07-01T10:31:00','2026-07-01T23:59:59.1234567','2026-07-01','10:30:00','2026-07-01T10:00:00+05:30','P1',10.125,12345678901234567890.1234567890,42,-1.23,0.1,0.1,'6F9619FF-8B86-D011-B42D-00C04FC964FF','t',N'n','<a>1</a>',0x00FF,7), \
             (26,2,'2026-07-02T13:45:10.997','1900-01-01','0001-01-01','0001-01-01','00:00:00','2026-07-01T10:00:00-01:00','P2',NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL)").await;
        go(&mut c, "CREATE VIEW dbo.Sums AS SELECT Party, SUM(Wt) AS Wt FROM stock.[Order Hdr] GROUP BY Party").await;
        go(&mut c, "CREATE FUNCTION dbo.evil() RETURNS int AS BEGIN RETURN 1 END").await;
        c
    });

    suite(&a, &rt, &mut boss, &secret, None);
    #[cfg(feature = "odbc")]
    if let Ok(driver) = std::env::var("SOURCE_TEST_DRIVER") {
        suite(&a, &rt, &mut boss, &secret, Some(driver));
    }
}

fn suite(
    a: &Address,
    rt: &tokio::runtime::Runtime,
    boss: &mut Con,
    secret: &str,
    driver: Option<String>,
) {
    eprintln!("driver: {driver:?}");
    let mut addr = a.clone();
    addr.database = "source_test".into();
    let odbc = driver.is_some();
    addr.options
        .extend(driver.map(|d| ("driver".to_string(), d)));
    let plain = match odbc {
        true => addr.options.remove("encrypt").is_some(),
        false => addr.options.get("encrypt").is_some_and(|v| v == "no"),
    };
    let mut s = source::open_address(&addr).unwrap();
    let said = s.notice().unwrap_or_default();
    match (plain, odbc) {
        (true, true) => assert!(said.contains("old encryption"), "{said}"),
        (true, false) => assert!(said.contains("not encrypted"), "{said}"),
        _ => assert_eq!(said, ""),
    }
    assert!(
        s.describe().starts_with("SQL Server 20"),
        "{}",
        s.describe()
    );
    assert_eq!(s.access().unwrap(), Access::CanWrite);

    // the certificate is the server's own
    let mut strict = addr.clone();
    strict.options.clear();
    if !odbc && !plain {
        assert!(matches!(
            source::open_address(&strict).err(),
            Some(Error::Certificate(_))
        ));
    }
    let mut wrong = addr.clone();
    wrong.password = "no".into();
    assert!(matches!(
        source::open_address(&wrong).err(),
        Some(Error::Login(_))
    ));

    addr.user = "source_reader".into();
    addr.password = secret.into();
    let mut s = source::open_address(&addr).unwrap();
    assert_eq!(s.access().unwrap(), Access::ReadOnly);
    let cat = s.catalog().unwrap();
    let names: Vec<&str> = cat.tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["dbo.Party", "dbo.Sums", "stock.Order Hdr"]);
    let o = cat.table("order hdr").unwrap();
    assert_eq!(o.rows, Some(2));
    assert_eq!(
        o.indexes,
        [
            vec!["Yr".to_string(), "No".into()],
            vec!["Dt".into(), "Party".into()]
        ]
    );
    let kinds: Vec<Kind> = o.columns.iter().map(|c| c.kind).collect();
    use Kind::*;
    assert_eq!(
        kinds,
        [
            Int, Int, DateTime, DateTime, DateTime, Date, Text, DateTime, Text, Num, Num, Int, Num,
            Num, Num, Text, Text, Text, Text, Text, Text, Int
        ]
    );
    assert_eq!(o.column("Wt").unwrap().declared, "decimal(18,3)");
    assert_eq!(
        cat.table("Party").unwrap().column("Grp").unwrap().declared,
        "varchar(6)"
    );
    assert_eq!(cat.links.len(), 1);
    assert_eq!(
        (
            cat.links[0].from_table.as_str(),
            cat.links[0].to_table.as_str()
        ),
        ("stock.Order Hdr", "dbo.Party")
    );

    let db = s.load_all(&Limits::default()).unwrap();
    let o = db
        .tables
        .iter()
        .find(|t| t.name == "stock.Order Hdr")
        .unwrap();
    let cell = |c: &str, r: usize| {
        let c = o.columns.iter().find(|x| x.name == c).unwrap();
        match &c.cells[r] {
            Value::Text(t) => t.to_string(),
            Value::DateTime(t) => t.to_string(),
            Value::Date(t) => t.to_string(),
            Value::Num(n) => n.to_string(),
            Value::Int(n) => n.to_string(),
            v => format!("{v:?}"),
        }
    };
    for (c, want) in [
        ("Dt", "2026-07-01 00:00:00"),
        ("Sm", "2026-07-01 10:31:00"),
        ("D2", "2026-07-01 23:59:59.123456700"),
        ("Dy", "2026-07-01"),
        ("Tm", "10:30:00"),
        ("Off", "2026-07-01 10:00:00"),
        ("Party", "P1   "),
        ("Wt", "10.125"),
        ("Big", "12345678901234567000"),
        ("Whole", "42"),
        ("Amt", "-1.23"),
        ("Fl", "0.1"),
        ("Rl", "0.1"),
        ("Id", "6F9619FF-8B86-D011-B42D-00C04FC964FF"),
        ("Txt", "t"),
        ("Nx", "n"),
        ("X", "<a>1</a>"),
        ("Pic", "(file)"),
        ("Rv", "(file)"),
        ("odd ] name", "7"),
    ] {
        assert_eq!(cell(c, 0), want, "{c}");
    }
    assert_eq!(cell("Dt", 1), "2026-07-02 13:45:10.997");
    assert_eq!(cell("Sm", 1), "1900-01-01 00:00:00");
    if !odbc {
        // FreeTDS writes the year 1 as `1`
        assert_eq!(cell("Dy", 1), "0001-01-01");
    }
    assert_eq!(cell("Wt", 1), "Null");

    let r = s
        .select(
            "WITH o AS (SELECT Party, Wt, Dt FROM stock.[Order Hdr] WHERE Dt >= :from AND Dt < DATEADD(day, 1, :to)) \
             SELECT o.Dt, p.Name AS [NAME], SUM(o.Wt) AS W, COUNT(*) AS n, CAST(o.Dt AS date) AS D FROM o JOIN dbo.Party p ON p.Code = o.Party \
             GROUP BY o.Dt, p.Name ORDER BY o.Dt",
            d(2026, 7, 2),
            d(2026, 7, 2),
        )
        .unwrap();
    assert_eq!(r.table.rows, 1);
    assert_eq!(r.table.columns[1].cells[0], Value::text("Zoë ₹"));
    assert_eq!(r.table.columns[4].cells[0], Value::Date(d(2026, 7, 2)));
    let r = s
        .select(
            "SELECT p.Code, STUFF((SELECT ', ' + CAST(o.No AS varchar(10)) FROM stock.[Order Hdr] o WHERE o.Party = p.Code ORDER BY o.No FOR XML PATH(''), TYPE).value('.', 'nvarchar(max)'), 1, 2, '') AS nos FROM dbo.Party p ORDER BY p.Code",
            d(2026, 7, 2),
            d(2026, 7, 2),
        )
        .unwrap();
    assert_eq!(r.table.columns[1].cells[1], Value::text("2"));
    // filters
    let r = s
        .read(&Read {
            table: "Order Hdr".into(),
            columns: vec!["No".into()],
            filter: Filter::And(vec![
                Filter::Days {
                    column: "Dt".into(),
                    from: d(2026, 7, 1),
                    to: d(2026, 7, 1),
                },
                Filter::In {
                    column: "Party".into(),
                    values: vec![Value::text("P1"), Value::text("it's")],
                },
            ]),
            limit: Some(1),
            newest_by: Some("Dt".into()),
            ..Read::default()
        })
        .unwrap();
    assert_eq!(
        (r.table.columns[0].cells.as_slice(), r.cut),
        ([Value::Int(1)].as_slice(), None)
    );

    // somebody holds the table: we read anyway
    rt.block_on(go(
        boss,
        "BEGIN TRAN; UPDATE stock.[Order Hdr] SET Wt = 5 WHERE No = 1",
    ));
    let t = std::time::Instant::now();
    s.read(&Read::all("Order Hdr")).unwrap();
    assert!(t.elapsed().as_millis() < 1000);
    // a lock on the structure itself: give up soon
    rt.block_on(go(boss, "ALTER TABLE stock.[Order Hdr] ADD More int"));
    s.limits().lock_seconds = 1;
    let e = s.select(
        "SELECT COUNT(*) AS n FROM stock.[Order Hdr]",
        d(2026, 7, 1),
        d(2026, 7, 1),
    );
    assert!(matches!(e, Err(Error::Locked(_))), "{e:?}");
    rt.block_on(go(boss, "ROLLBACK"));

    // too slow: stopped here and on the server
    let slow = "WITH a AS (SELECT 1 AS x UNION ALL SELECT x + 1 FROM a WHERE x < 5000), b AS (SELECT a.x FROM a CROSS JOIN a c) \
                SELECT SUM(CAST(b.x AS bigint) * d.x) AS s FROM b CROSS JOIN b d OPTION (MAXRECURSION 0)";
    s.limits().seconds = 2;
    let t = std::time::Instant::now();
    let e = s.select(slow, d(2026, 7, 1), d(2026, 7, 1));
    assert!(matches!(e, Err(Error::Timeout(_))), "{e:?}");
    assert!(t.elapsed().as_secs() < 5);
    std::thread::sleep(std::time::Duration::from_millis(500));
    let left = rt.block_on(async {
        boss.simple_query("SELECT COUNT(*) FROM sys.dm_exec_sessions s LEFT JOIN sys.dm_exec_requests r ON r.session_id = s.session_id \
              WHERE s.login_name = 'source_reader' AND (r.session_id IS NOT NULL OR s.open_transaction_count > 0)")
            .await.unwrap().into_row().await.unwrap().unwrap().get::<i32, _>(0)
    });
    assert_eq!(
        left,
        Some(0),
        "something still runs or is still open on the server"
    );
    // and the connection still works after that
    s.limits().seconds = 60;
    s.limits().rows = 1;
    let r = s.read(&Read::all("Order Hdr")).unwrap();
    assert_eq!((r.table.rows, r.cut), (1, Some("rows")));
    for bad in [
        "SELECT 1 DELETE FROM dbo.Party",
        "SELECT dbo.evil()",
        "SELECT * INTO dbo.x FROM dbo.Party",
        "SELECT 1; SELECT 2",
    ] {
        assert!(
            matches!(
                s.select(bad, d(2026, 7, 1), d(2026, 7, 1)),
                Err(Error::Refused(_))
            ),
            "{bad}"
        );
    }
}
