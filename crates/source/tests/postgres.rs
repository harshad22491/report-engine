//! Against a real PostgreSQL. `SOURCE_TEST_POSTGRES=postgres://postgres:pw@127.0.0.1:15432/postgres`
//! (a throwaway server; makes a database `source_test`). Skipped when unset.
#![cfg(feature = "postgres")]
mod made;
use chrono::NaiveDate;
use model::{Kind, Value};
use source::{Access, Address, Error, Filter, Limits, Read};

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}
#[test]
fn reads_everything_and_changes_nothing() {
    let Ok(all) = std::env::var("SOURCE_TEST_POSTGRES") else {
        return eprintln!("skipped: no SOURCE_TEST_POSTGRES");
    };
    let a = Address::parse(&all).unwrap();
    let con = |db: &str| {
        postgres::Config::new()
            .host(&a.host)
            .port(a.port.unwrap())
            .user(&a.user)
            .password(&a.password)
            .dbname(db)
            .connect(postgres::NoTls)
            .unwrap()
    };
    let mut boss = con("postgres");
    boss.batch_execute("DROP DATABASE IF EXISTS source_test")
        .unwrap();
    boss.batch_execute("DROP ROLE IF EXISTS source_reader")
        .unwrap();
    boss.batch_execute("CREATE DATABASE source_test").unwrap();
    boss.batch_execute("ALTER DATABASE source_test SET timezone = 'Asia/Kolkata'")
        .unwrap();
    let mut boss = con("source_test");
    boss.batch_execute(
        "CREATE SCHEMA stock; CREATE DOMAIN code AS varchar(6);
         CREATE TABLE party (code char(5) PRIMARY KEY, name varchar(40), act boolean, grp code);
         CREATE TABLE stock.\"Order Hdr\" (yr smallint, no int, dt timestamp, dy date, tm time, tz timestamptz, party char(5) REFERENCES party, wt numeric(18,3),
            free numeric, whole numeric(9,0), amt money, fl float8, rl real, id uuid, txt text, js jsonb, pic bytea, arr int[], \"od\"\"d\" int, PRIMARY KEY (yr, no));
         CREATE INDEX ix ON stock.\"Order Hdr\"(dt, party);
         INSERT INTO party VALUES ('P1','One',true,'a'),('P2','Zoë ₹',false,'b');
         INSERT INTO stock.\"Order Hdr\" VALUES
           (26,1,'2026-07-01','2026-07-01','10:30','2026-07-01 23:00+05:30','P1',10.125,1234567890.000012345,42,-1.23,0.1,0.1,'6f9619ff-8b86-d011-b42d-00c04fc964ff','t','{\"a\":1}','\\x00ff','{1,2}',7),
           (26,2,'2026-07-02 13:45:10.997','infinity',NULL,NULL,'P2',-0.005,'NaN',100000,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL);
         CREATE VIEW sums AS SELECT party, sum(wt) AS wt FROM stock.\"Order Hdr\" GROUP BY party;
         CREATE TABLE moves (dt date, n int) PARTITION BY RANGE (dt);
         CREATE TABLE moves_a PARTITION OF moves FOR VALUES FROM ('2026-01-01') TO ('2027-01-01');
         INSERT INTO moves SELECT DATE '2026-01-01' + g % 300, g FROM generate_series(1, 20000) g;
         CREATE TABLE secret (x int);
         CREATE FUNCTION evil() RETURNS int LANGUAGE sql AS 'SELECT 1';
         CREATE ROLE source_reader LOGIN;
         GRANT USAGE ON SCHEMA stock TO source_reader; GRANT SELECT ON party, stock.\"Order Hdr\", sums, moves TO source_reader; ANALYZE;",
    )
    .unwrap();
    let mut addr = a.clone();
    addr.database = "source_test".into();
    let mut s = source::open_address(&addr).unwrap();
    assert_eq!(s.access().unwrap(), Access::CanWrite);
    // even the owner cannot write through us: the server refuses
    let e = s.select("SELECT nextval('x')", d(2026, 1, 1), d(2026, 1, 1));
    assert!(matches!(e, Err(Error::Refused(_))));
    addr.user = "source_reader".into();
    let secret = made::secret();
    boss.batch_execute(&format!("ALTER ROLE source_reader PASSWORD '{secret}'"))
        .unwrap();
    addr.password = secret;
    let mut s = source::open_address(&addr).unwrap();
    eprintln!("{}", s.describe());
    assert_eq!(s.access().unwrap(), Access::ReadOnly);
    let cat = s.catalog().unwrap();
    let names: Vec<&str> = cat.tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "public.moves",
            "public.party",
            "public.sums",
            "stock.Order Hdr"
        ]
    );
    assert_eq!(cat.tables[0].rows, Some(20000));
    let o = cat.table("order hdr").unwrap();
    assert_eq!(
        o.indexes,
        [
            vec!["yr".to_string(), "no".into()],
            vec!["dt".into(), "party".into()]
        ]
    );
    assert_eq!(cat.links.len(), 1);
    use Kind::*;
    let kinds: Vec<Kind> = o.columns.iter().map(|c| c.kind).collect();
    assert_eq!(
        kinds,
        [
            Int, Int, DateTime, Date, Text, DateTime, Text, Num, Num, Int, Num, Num, Num, Text,
            Text, Text, Text, Text, Int
        ]
    );
    assert_eq!(
        cat.table("party").unwrap().column("grp").unwrap().declared,
        "character varying(6)"
    );
    let db = s.load_all(&Limits::default()).unwrap();
    let o = db
        .tables
        .iter()
        .find(|t| t.name == "stock.Order Hdr")
        .unwrap();
    let c = |n: &str, r: usize| o.columns.iter().find(|x| x.name == n).unwrap().cells[r].clone();
    let t = Value::text;
    let time = |s: &str| Value::DateTime(source::convert::iso(s).unwrap());
    assert_eq!(c("dt", 1), time("2026-07-02 13:45:10.997"));
    assert_eq!(c("tz", 0), time("2026-07-01 23:00:00"));
    assert_eq!(
        (c("dy", 0), c("dy", 1)),
        (Value::Date(d(2026, 7, 1)), Value::Null)
    );
    assert_eq!(
        (c("wt", 0), c("wt", 1)),
        (Value::Num(10.125), Value::Num(-0.005))
    );
    assert_eq!(
        (c("free", 0), c("free", 1)),
        (Value::Num(1234567890.000012345), Value::Null)
    );
    assert_eq!(
        (c("whole", 0), c("whole", 1)),
        (Value::Int(42), Value::Int(100000))
    );
    assert_eq!(
        (c("amt", 0), c("rl", 0), c("party", 0)),
        (Value::Num(-1.23), Value::Num(0.1), t("P1   "))
    );
    assert_eq!(
        (c("id", 0), c("js", 0), c("pic", 0)),
        (
            t("6f9619ff-8b86-d011-b42d-00c04fc964ff"),
            t("{\"a\": 1}"),
            t("(file)")
        )
    );

    assert_eq!((c("arr", 0), c("tm", 0)), (t("{1,2}"), t("10:30:00")));

    let r = s
        .select(
            "SELECT o.dt, p.name, sum(o.no) AS n, count(*) AS k, o.dt::date AS dd, o.tz AS tz, p.act FROM stock.\"Order Hdr\" o JOIN public.party p ON p.code = o.party \
             WHERE o.dt >= :from AND o.dt < :to + 1 GROUP BY o.dt, p.name, o.tz, p.act",
            d(2026, 7, 1),
            d(2026, 7, 1),
        )
        .unwrap();
    let row: Vec<Value> = r.table.columns.iter().map(|c| c.cells[0].clone()).collect();
    assert_eq!(
        row,
        [
            time("2026-07-01"),
            t("One"),
            Value::Int(1),
            Value::Int(1),
            Value::Date(d(2026, 7, 1)),
            time("2026-07-01 23:00:00"),
            Value::Bool(true)
        ]
    );
    let r = s
        .read(&Read {
            table: "moves".into(),
            filter: Filter::Days {
                column: "dt".into(),
                from: d(2026, 1, 1),
                to: d(2026, 1, 2),
            },
            ..Read::default()
        })
        .unwrap();
    assert_eq!(r.table.rows, 20000 / 300 * 2 + 1);

    boss.batch_execute("BEGIN; LOCK TABLE party IN ACCESS EXCLUSIVE MODE")
        .unwrap();
    s.limits().lock_seconds = 1;
    let e = s.read(&Read::all("party"));
    assert!(matches!(e, Err(Error::Locked(_))), "{e:?}");
    boss.batch_execute("ROLLBACK").unwrap();
    s.limits().seconds = 1;
    let e = s.select(
        "SELECT sum(a.n) AS s FROM moves a, moves b, moves c",
        d(2026, 7, 1),
        d(2026, 7, 1),
    );
    assert!(matches!(e, Err(Error::Timeout(_))), "{e:?}");
    s.limits().seconds = 60;
    s.limits().rows = 100;
    let r = s
        .select(
            "SELECT a.n FROM moves a, moves b",
            d(2026, 7, 1),
            d(2026, 7, 1),
        )
        .unwrap();
    assert_eq!((r.table.rows, r.cut), (100, Some("rows")));
    assert!(r.seconds < 2.0, "{}", r.seconds);
}
