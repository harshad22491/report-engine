//! SQLite files and folders of exports.
use chrono::NaiveDate;
use model::{Kind, Value};
use source::{Error, Filter, Limits, Read};

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}
fn scratch(name: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("source-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn sqlite_file() {
    let dir = scratch("sqlite");
    let f = dir.join("a b?.db");
    let c = rusqlite::Connection::open(&f).unwrap();
    c.execute_batch(
        "CREATE TABLE party (code CHAR(5) PRIMARY KEY, name VARCHAR(40), active BIT);
         CREATE TABLE \"Order Hdr\" (no INTEGER PRIMARY KEY, dt DATETIME, party CHAR(5) REFERENCES party,
            wt DECIMAL(18,3), qty DECIMAL(9), day DATE, pic BLOB, x);
         CREATE INDEX ix ON \"Order Hdr\"(dt, party);
         CREATE VIEW v AS SELECT party, sum(wt) AS wt FROM \"Order Hdr\" GROUP BY party;
         INSERT INTO party VALUES ('P1   ','One',1),('P2   ','It''s',0);
         INSERT INTO \"Order Hdr\" VALUES
           (1,'2026-07-01 00:00:00','P1   ',10.5,3,'2026-07-01',x'00ff','a'),
           (2,'2026-07-02 13:45:10.500','P2   ',11,4,'2026-07-02',NULL,'b'),
           (3,'0000-00-00 00:00:00','P2   ',NULL,'','',NULL,NULL);",
    )
    .unwrap();
    drop(c);
    let mut s = source::open(f.to_str().unwrap()).unwrap();
    let cat = s.catalog().unwrap();
    assert_eq!(cat.tables.len(), 3);
    let o = cat.table("order hdr").unwrap();
    assert_eq!(o.rows, Some(3));
    assert_eq!(
        o.indexes,
        [vec!["no".to_string()], vec!["dt".into(), "party".into()]]
    );
    let kinds: Vec<Kind> = o.columns.iter().map(|c| c.kind).collect();
    use Kind::*;
    assert_eq!(kinds, [Int, DateTime, Text, Num, Int, Date, Text, Text]);
    assert_eq!(cat.links.len(), 1);
    assert_eq!(cat.links[0].to_columns, ["code"]);

    let db = s.load_all(&Limits::default()).unwrap();
    assert_eq!(db.tables.len(), 2);
    let o = &db.tables[1];
    assert_eq!(
        o.columns[1].cells[1],
        Value::DateTime(source::convert::iso("2026-07-02 13:45:10.5").unwrap())
    );
    assert_eq!(o.columns[1].cells[2], Value::Null);
    assert_eq!(o.columns[2].cells[0], Value::text("P1   "));
    assert_eq!(o.columns[3].cells[1], Value::Num(11.0));
    assert_eq!(o.columns[5].cells[0], Value::Date(d(2026, 7, 1)));
    assert_eq!(o.columns[6].cells[0], Value::text("(file)"));
    assert_eq!(db.tables[0].columns[2].cells[0], Value::Bool(true));

    let r = s
        .read(&Read {
            table: "Order Hdr".into(),
            columns: vec!["no".into()],
            filter: Filter::And(vec![
                Filter::Days {
                    column: "dt".into(),
                    from: d(2026, 7, 2),
                    to: d(2026, 7, 2),
                },
                Filter::In {
                    column: "party".into(),
                    values: vec![Value::text("P2   ")],
                },
            ]),
            ..Read::default()
        })
        .unwrap();
    assert_eq!(r.table.columns[0].cells, [Value::Int(2)]);
    let r = s
        .select(
            "SELECT o.dt, p.name AS \"NAME\", sum(o.wt) AS w, date(o.dt) AS d FROM \"Order Hdr\" o JOIN party p ON p.code = o.party \
             WHERE o.dt >= :from AND o.dt < date(:to, '+1 day') GROUP BY o.no ORDER BY o.no",
            d(2026, 7, 1),
            d(2026, 7, 2),
        )
        .unwrap();
    assert_eq!(r.table.rows, 2);
    assert_eq!(r.table.columns[0].kind, DateTime);
    assert_eq!(r.table.columns[3].cells[1], Value::Date(d(2026, 7, 2)));
    assert_eq!(r.table.columns[1].cells[1], Value::text("It's"));

    // time and row caps
    s.limits().seconds = 1;
    let e = s.select(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT max(i) FROM n",
        d(2026, 7, 1),
        d(2026, 7, 1),
    );
    assert!(matches!(e, Err(Error::Timeout(_))), "{e:?}");
    s.limits().rows = 2;
    let r = s.read(&Read::all("Order Hdr")).unwrap();
    assert_eq!((r.table.rows, r.cut), (2, Some("rows")));
    assert!(matches!(
        s.select("DELETE FROM party", d(2026, 7, 1), d(2026, 7, 1)),
        Err(Error::Refused(_))
    ));
}

#[test]
fn folder_of_exports() {
    let dir = scratch("folder");
    std::fs::write(
        dir.join("sales.csv"),
        "Sales register\n\nBill No,Bill Date,Party Code,Amount,Qty\n1,03/04/2026,007,\"1,23,456.50\",3\n2,25/04/2026,012,-5,\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("due.csv"),
        "No;Due;Rate\n1;05/06/2026 10:30;1.234,50\n2;07/06/2026 00:00;3,25\n",
    )
    .unwrap();
    // UTF-16, tabs, and a name in the old Windows code page
    let t: Vec<u8> = std::iter::once(0xfeffu16)
        .chain("Id\tName\n1\tZoë\n".encode_utf16())
        .flat_map(|u| u.to_le_bytes())
        .collect();
    std::fs::write(dir.join("names.txt"), t).unwrap();
    std::fs::write(dir.join("old.csv"), b"Id,Name\n1,Zo\xeb\n").unwrap();
    let mut s = source::open(dir.to_str().unwrap()).unwrap();
    let db = s.load_all(&Limits::default()).unwrap();
    let t = |n: &str| db.tables.iter().find(|t| t.name == n).unwrap();
    let sales = t("sales");
    let kinds: Vec<Kind> = sales.columns.iter().map(|c| c.kind).collect();
    use Kind::*;
    assert_eq!(kinds, [Int, Date, Text, Num, Int]);
    assert_eq!(sales.columns[1].cells[0], Value::Date(d(2026, 4, 3)));
    assert_eq!(sales.columns[2].cells[0], Value::text("007"));
    assert_eq!(sales.columns[3].cells[0], Value::Num(123456.5));
    assert_eq!(t("due").columns[1].kind, DateTime);
    assert_eq!(t("due").columns[1].cells[0].as_date(), Some(d(2026, 6, 5)));
    assert_eq!(t("due").columns[2].cells[0], Value::Num(1234.5));
    assert_eq!(t("names").columns[1].cells[0], Value::text("Zoë"));
    assert_eq!(t("old").columns[1].cells[0], Value::text("Zoë"));
    let r = s
        .select(
            "SELECT \"Bill No\" FROM sales WHERE \"Bill Date\" BETWEEN :from AND :to",
            d(2026, 4, 25),
            d(2026, 4, 30),
        )
        .unwrap();
    assert_eq!(r.table.columns[0].cells, [Value::Int(2)]);
}
