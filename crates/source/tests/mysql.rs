//! Against real MySQL and MariaDB servers. `SOURCE_TEST_MYSQL=mysql://root:pw@127.0.0.1:13306/mysql mysql://...`
//! (throwaway servers, separated by blanks; makes a database `source_test`). Skipped when unset.
#![cfg(feature = "mysql")]
mod made;
use chrono::NaiveDate;
use model::{Kind, Value};
use mysql::prelude::Queryable;
use source::{Access, Address, Error, Limits, Read};

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}
#[test]
fn reads_everything_and_changes_nothing() {
    let Ok(all) = std::env::var("SOURCE_TEST_MYSQL") else {
        return eprintln!("skipped: no SOURCE_TEST_MYSQL");
    };
    for a in all.split_whitespace() {
        one(Address::parse(a).unwrap());
    }
}
fn one(a: Address) {
    let secret = made::secret();
    let o = mysql::OptsBuilder::new()
        .ip_or_hostname(Some(a.host.clone()))
        .tcp_port(a.port.unwrap())
        .prefer_socket(false)
        .user(Some(a.user.clone()))
        .pass(Some(a.password.clone()));
    let mut boss = mysql::Conn::new(o).unwrap();
    for q in [
        "SET sql_mode = ''",
        "DROP DATABASE IF EXISTS source_test",
        "CREATE DATABASE source_test CHARACTER SET utf8mb4",
        "USE source_test",
        "DROP USER IF EXISTS source_reader",
        &format!("CREATE USER source_reader IDENTIFIED BY '{secret}'"),
        "GRANT SELECT ON source_test.* TO source_reader",
        "CREATE TABLE party (code CHAR(5) PRIMARY KEY, name VARCHAR(40), act BIT(1), kind ENUM('a','b')) ENGINE=InnoDB",
        "CREATE TABLE `Order Hdr` (yr SMALLINT, no INT UNSIGNED, dt DATETIME(3), dy DATE, tm TIME, ts TIMESTAMP NULL, party CHAR(5), wt DECIMAL(18,3), \
           whole DECIMAL(9,0), fl DOUBLE, rl FLOAT, big BIGINT UNSIGNED, tiny TINYINT(1), txt LONGTEXT, js JSON, pic BLOB, y YEAR, `od``d` INT, \
           PRIMARY KEY (yr, no), KEY ix (dt, party), CONSTRAINT fk FOREIGN KEY (party) REFERENCES party(code)) ENGINE=InnoDB",
        "INSERT INTO party VALUES ('P1','One',1,'a'),('P2','Zoë ₹',0,'b')",
        "INSERT INTO `Order Hdr` VALUES (26,1,'2026-07-01 00:00:00','2026-07-01','10:30:00','2026-07-01 10:00:00','P1',10.125,42,0.1,0.1,18446744073709551615,1,'t\\\\x','{\"a\": 1}',x'00ff',2026,7), \
           (26,2,'2026-07-02 13:45:10.997','0000-00-00','-25:00:01',NULL,'P2',NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL)",
        "CREATE VIEW sums AS SELECT party, SUM(wt) AS wt FROM `Order Hdr` GROUP BY party",
        "CREATE TABLE seq (n INT PRIMARY KEY)",
        "INSERT INTO seq WITH RECURSIVE s(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM s WHERE n < 900) SELECT n FROM s",
        "ANALYZE TABLE party, `Order Hdr`, seq",
    ] {
        boss.query_drop(q).unwrap_or_else(|e| panic!("{q}: {e}"));
    }
    let mut addr = a.clone();
    addr.database = "source_test".into();
    let mut s = source::open_address(&addr).unwrap();
    eprintln!("{}", s.describe());
    assert_eq!(s.access().unwrap(), Access::CanWrite);
    addr.password = "no".into();
    assert!(matches!(
        source::open_address(&addr).err(),
        Some(Error::Login(_))
    ));
    addr.user = "source_reader".into();
    addr.password = secret;
    let mut s = source::open_address(&addr).unwrap();
    assert_eq!(s.access().unwrap(), Access::ReadOnly);
    let cat = s.catalog().unwrap();
    assert_eq!(cat.tables.len(), 4);
    let o = cat.table("order hdr").unwrap();
    assert_eq!(o.rows, Some(2));
    // the server adds an index for the foreign key by itself
    assert_eq!(
        o.indexes,
        [
            vec!["yr".to_string(), "no".into()],
            vec!["party".into()],
            vec!["dt".into(), "party".into()]
        ]
    );
    assert_eq!(cat.links.len(), 1);
    assert_eq!(
        (
            cat.links[0].from_columns[0].as_str(),
            cat.links[0].to_table.as_str()
        ),
        ("party", "party")
    );
    let kinds: Vec<Kind> = o.columns.iter().map(|c| c.kind).collect();
    use Kind::*;
    assert_eq!(
        kinds,
        [
            Int, Int, DateTime, Date, Text, DateTime, Text, Num, Int, Num, Num, Int, Int, Text,
            Text, Text, Int, Int
        ]
    );
    let db = s.load_all(&Limits::default()).unwrap();
    let o = db.tables.iter().find(|t| t.name == "Order Hdr").unwrap();
    let c = |n: &str, r: usize| o.columns.iter().find(|x| x.name == n).unwrap().cells[r].clone();
    let t = Value::text;
    assert_eq!(c("dt", 1).as_date(), Some(d(2026, 7, 2)));
    assert_eq!(c("dy", 1), Value::Null);
    assert_eq!(c("dy", 0), Value::Date(d(2026, 7, 1)));
    assert_eq!((c("tm", 0), c("tm", 1)), (t("10:30:00"), t("-25:00:01")));
    assert_eq!(
        (c("wt", 0), c("whole", 0), c("fl", 0), c("rl", 0)),
        (
            Value::Num(10.125),
            Value::Int(42),
            Value::Num(0.1),
            Value::Num(0.1)
        )
    );
    assert_eq!(
        (c("txt", 0), c("pic", 0), c("y", 0), c("od`d", 0)),
        (t("t\\x"), t("(file)"), Value::Int(2026), Value::Int(7))
    );
    let p = db.tables.iter().find(|t| t.name == "party").unwrap();
    assert_eq!(
        (p.columns[1].cells[1].clone(), p.columns[2].cells[0].clone()),
        (t("Zoë ₹"), Value::Bool(true))
    );

    let r = s
        .select(
            "SELECT o.dt, p.name, SUM(o.no) AS n, CAST(o.dt AS DATE) AS dd, CONCAT(o.no, 'x') AS k, IF(p.act, 'Y', 'N') AS a FROM `Order Hdr` o \
             JOIN party p ON p.code = o.party WHERE o.dt >= :from AND o.dt < DATE_ADD(:to, INTERVAL 1 DAY) AND :from <= :to GROUP BY o.dt, p.name, o.no, p.act",
            d(2026, 7, 2),
            d(2026, 7, 2),
        )
        .unwrap();
    assert_eq!(r.table.rows, 1);
    let row: Vec<Value> = r
        .table
        .columns
        .iter()
        .skip(1)
        .map(|c| c.cells[0].clone())
        .collect();
    assert_eq!(
        row,
        [
            t("Zoë ₹"),
            Value::Int(2),
            Value::Date(d(2026, 7, 2)),
            t("2x"),
            t("N")
        ]
    );

    // a writer in the middle of its work does not stop us
    boss.query_drop("BEGIN").unwrap();
    boss.query_drop("UPDATE party SET name = 'x'").unwrap();
    let at = std::time::Instant::now();
    s.read(&Read::all("party")).unwrap();
    assert!(at.elapsed().as_millis() < 1000);
    boss.query_drop("ROLLBACK").unwrap();
    // a table that is locked outright: give up soon
    boss.query_drop("LOCK TABLES party WRITE").unwrap();
    s.limits().lock_seconds = 1;
    let e = s.read(&Read::all("party"));
    assert!(matches!(e, Err(Error::Locked(_))), "{e:?}");
    boss.query_drop("UNLOCK TABLES").unwrap();

    s.limits().seconds = 2;
    let at = std::time::Instant::now();
    let e = s.select(
        "SELECT SUM(a.n * b.n + c.n) AS s FROM seq a, seq b, seq c, seq d",
        d(2026, 7, 1),
        d(2026, 7, 1),
    );
    assert!(matches!(e, Err(Error::Timeout(_))), "{e:?}");
    assert!(at.elapsed().as_secs() < 5);
    s.limits().rows = 10;
    let r = s
        .select("SELECT n FROM seq", d(2026, 7, 1), d(2026, 7, 1))
        .unwrap();
    assert_eq!((r.table.rows, r.cut), (10, Some("rows")));
    let r = s.read(&Read::all("seq")).unwrap();
    assert_eq!((r.table.rows, r.cut), (10, Some("rows")));
}
