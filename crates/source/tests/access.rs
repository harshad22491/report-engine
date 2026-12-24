//! Microsoft Access. `SOURCE_TEST_ACCESS` names the well-known Northwind sample (.mdb), which is not kept
//! here; its totals are public knowledge. The damaged copies are made while the test runs.
use chrono::NaiveDate;
use model::{Kind, Value};
use source::{open, Error, Source};

fn sample() -> Option<Vec<u8>> {
    match std::env::var("SOURCE_TEST_ACCESS") {
        Ok(p) => Some(std::fs::read(p).unwrap()),
        Err(_) => {
            eprintln!("skipped: no SOURCE_TEST_ACCESS");
            None
        }
    }
}
fn scratch(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("source-access-{}-{name}", std::process::id()))
}
fn one(s: &mut dyn Source, sql: &str) -> Value {
    let d = NaiveDate::from_ymd_opt(1995, 1, 1).unwrap();
    s.select(sql, d, d).unwrap().table.columns[0].cells[0].clone()
}

#[test]
fn northwind() {
    let Some(bytes) = sample() else { return };
    let p = scratch("n.mdb");
    std::fs::write(&p, &bytes).unwrap();
    let mut s = open(p.to_str().unwrap()).unwrap();
    let s = s.as_mut();
    let n = |s: &mut dyn Source, q: &str| one(s, q).as_f64().unwrap();
    assert_eq!(n(s, "SELECT COUNT(*) FROM Orders"), 830.0);
    let lines =
        "SELECT ROUND(SUM(UnitPrice * Quantity * (1 - Discount)), 2) FROM \"Order Details\"";
    assert_eq!(n(s, lines), 1_265_793.04);
    assert_eq!(n(s, "SELECT ROUND(SUM(Freight), 2) FROM Orders"), 64_942.69);
    let cat = s.catalog().unwrap();
    let kind = |t: &str, c: &str| cat.table(t).unwrap().column(c).unwrap().kind;
    assert_eq!(kind("Orders", "OrderDate"), Kind::Date);
    assert_eq!(kind("Products", "Discontinued"), Kind::Bool);
    assert_eq!(kind("Customers", "CustomerID"), Kind::Text);
    assert!(
        cat.table("Orders")
            .unwrap()
            .column("OrderID")
            .unwrap()
            .primary_key
    );
    let links = |a: &str, b: &str| {
        cat.links
            .iter()
            .any(|l| l.from_table == a && l.to_table == b)
    };
    assert!(links("Order Details", "Orders") && links("Orders", "Customers"));
    // the file itself is not touched
    assert!(std::fs::read(&p).unwrap() == bytes);
    std::fs::remove_file(&p).unwrap();
}

/// A damaged file gives an error or fewer rows; it never takes the program down or hangs it.
#[test]
fn damaged() {
    let Some(bytes) = sample() else { return };
    let p = scratch("d.mdb");
    let mut seed = 7u64;
    let mut next = |n: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % n
    };
    let mut opened = 0;
    for i in 0..150 {
        let mut b = bytes.clone();
        for _ in 0..[1, 20, 400][i % 3] {
            let at = next(b.len());
            b[at] = next(256) as u8;
        }
        if i % 10 == 0 {
            b.truncate(next(b.len()));
        }
        std::fs::write(&p, &b).unwrap();
        let start = std::time::Instant::now();
        match open(p.to_str().unwrap()) {
            Ok(_) => opened += 1,
            Err(e) => assert!(
                matches!(e, Error::Open(_) | Error::Login(_) | Error::Refused(_)),
                "{e:?}"
            ),
        }
        assert!(
            start.elapsed().as_secs() < 20,
            "copy {i} took {:?}",
            start.elapsed()
        );
    }
    eprintln!("{opened} of 150 damaged copies could still be opened");
    std::fs::remove_file(&p).unwrap();
}
