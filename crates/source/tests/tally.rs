//! Tally: a file and the program's port, both made up here while the test runs.
use chrono::NaiveDate;
use model::{Table, Value};
use source::{open, Source};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

fn masters() -> String {
    let mut s = String::from("<ENVELOPE>\r\n<BODY><IMPORTDATA><REQUESTDATA>");
    let mut one = |tag: &str, name: &str, inside: &str| {
        s.push_str(&format!("<TALLYMESSAGE xmlns:UDF=\"TallyUDF\"><{tag} NAME=\"{name}\" RESERVEDNAME=\"\"><GUID>{tag}-{name}</GUID>{inside}</{tag}></TALLYMESSAGE>\r\n"));
    };
    one("GROUP", "Sundry Debtors", "<PARENT>&#4; Primary</PARENT>");
    one("GROUP", "North", "<PARENT>Sundry Debtors</PARENT>");
    one("LEDGER", "First &amp; Sons", "<PARENT>North</PARENT><OPENINGBALANCE>-1,250.50</OPENINGBALANCE><ISBILLWISEON>Yes</ISBILLWISEON><LANGUAGENAME.LIST><NAME.LIST TYPE=\"String\"><NAME>First &amp; Sons</NAME><NAME>F01</NAME></NAME.LIST></LANGUAGENAME.LIST>");
    one(
        "LEDGER",
        "Second",
        "<PARENT>Sundry Debtors</PARENT><ISBILLWISEON>No</ISBILLWISEON>",
    );
    one(
        "LEDGER",
        "Sales",
        "<PARENT>Sales Accounts</PARENT><ISBILLWISEON>No</ISBILLWISEON>",
    );
    one(
        "LEDGER",
        "Tax",
        "<PARENT>Duties &amp; Taxes</PARENT><ISBILLWISEON>No</ISBILLWISEON>",
    );
    one("STOCKITEM", "Bolt 10", "<BASEUNITS>Nos</BASEUNITS><OPENINGBALANCE> 100 Nos</OPENINGBALANCE><OPENINGRATE>2.50/Nos</OPENINGRATE><OPENINGVALUE>-250.00</OPENINGVALUE>");
    one("GODOWN", "Main", "<PARENT/>");
    s + "</REQUESTDATA></IMPORTDATA></BODY></ENVELOPE>"
}
/// An invoice by item in `month`, with a character XML forbids and a bare `&`.
fn invoice(no: u32, month: u32, day: u32) -> String {
    format!(
        "<TALLYMESSAGE><VOUCHER VCHTYPE=\"Sales\"><DATE>2026{month:02}{day:02}</DATE><GUID>v-{no}</GUID><NARRATION>by van \u{4}& rail</NARRATION>\
         <VOUCHERTYPENAME>Sales</VOUCHERTYPENAME><VOUCHERNUMBER>{no}</VOUCHERNUMBER><PARTYLEDGERNAME>First &amp; Sons</PARTYLEDGERNAME>\
         <UDF:LORRYNO.LIST DESC=\"`LorryNo`\"><UDF:LORRYNO>GJ {no}</UDF:LORRYNO></UDF:LORRYNO.LIST>\
         <LEDGERENTRIES.LIST><LEDGERNAME>First &amp; Sons</LEDGERNAME><ISPARTYLEDGER>Yes</ISPARTYLEDGER><AMOUNT>-118.00</AMOUNT>\
         <BILLALLOCATIONS.LIST><NAME>{no}</NAME><BILLTYPE>New Ref</BILLTYPE><BILLCREDITPERIOD>30 Days</BILLCREDITPERIOD><AMOUNT>-118.00</AMOUNT></BILLALLOCATIONS.LIST></LEDGERENTRIES.LIST>\
         <LEDGERENTRIES.LIST><LEDGERNAME>Tax</LEDGERNAME><AMOUNT>18.00</AMOUNT></LEDGERENTRIES.LIST>\
         <ALLINVENTORYENTRIES.LIST><STOCKITEMNAME>Bolt 10</STOCKITEMNAME><ISDEEMEDPOSITIVE>No</ISDEEMEDPOSITIVE><RATE>10.00/Nos</RATE><AMOUNT>100.00</AMOUNT><ACTUALQTY> 10.5 Nos</ACTUALQTY><BILLEDQTY> 10 Nos</BILLEDQTY>\
         <BATCHALLOCATIONS.LIST><GODOWNNAME>Main</GODOWNNAME><BATCHNAME>B-7</BATCHNAME><AMOUNT>100.00</AMOUNT><ACTUALQTY> 10.5 Nos</ACTUALQTY></BATCHALLOCATIONS.LIST>\
         <ACCOUNTINGALLOCATIONS.LIST><LEDGERNAME>Sales</LEDGERNAME><AMOUNT>100.00</AMOUNT></ACCOUNTINGALLOCATIONS.LIST></ALLINVENTORYENTRIES.LIST>\
         <BANKALLOCATIONS.LIST>      </BANKALLOCATIONS.LIST></VOUCHER></TALLYMESSAGE>"
    )
}
/// Entered by ledger, the goods below it, and every ledger line under both names; paid in dollars.
fn by_ledger() -> String {
    let lines = |tag: &str| {
        format!(
            "<{tag}><LEDGERNAME>Second</LEDGERNAME><AMOUNT>-$ 10.00 @ 80.00/$ = -800.00</AMOUNT></{tag}>\
             <{tag}><LEDGERNAME>Sales</LEDGERNAME><AMOUNT>800.00</AMOUNT><INVENTORYALLOCATIONS.LIST><STOCKITEMNAME>Bolt 10</STOCKITEMNAME><ISDEEMEDPOSITIVE>No</ISDEEMEDPOSITIVE><AMOUNT>800.00</AMOUNT><ACTUALQTY>8 Box = 80 Nos</ACTUALQTY></INVENTORYALLOCATIONS.LIST></{tag}>"
        )
    };
    format!(
        "<TALLYMESSAGE><VOUCHER><DATE>20260705</DATE><GUID>x-1</GUID><VOUCHERTYPENAME>Sales</VOUCHERTYPENAME><VOUCHERNUMBER>X1</VOUCHERNUMBER>{}{}</VOUCHER></TALLYMESSAGE>",
        lines("ALLLEDGERENTRIES.LIST"),
        lines("LEDGERENTRIES.LIST")
    )
}
fn day_book(vouchers: &str) -> String {
    format!("<ENVELOPE><BODY><IMPORTDATA><REQUESTDATA>{vouchers}</REQUESTDATA></IMPORTDATA></BODY></ENVELOPE>")
}
fn utf16(s: &str) -> Vec<u8> {
    [0xFF, 0xFE]
        .into_iter()
        .chain(s.encode_utf16().flat_map(|u| u.to_le_bytes()))
        .collect()
}
fn d(m: u32, day: u32) -> Value {
    Value::Date(NaiveDate::from_ymd_opt(2026, m, day).unwrap())
}
fn any() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 7, 1).unwrap()
}
fn t(v: &str) -> Value {
    Value::text(v)
}
fn all(s: &mut dyn Source, table: &str) -> Table {
    s.select(&format!("SELECT * FROM {table}"), any(), any())
        .unwrap()
        .table
}
fn at(t: &Table, column: &str) -> Vec<Value> {
    let c = t.columns.iter().find(|c| c.name == column);
    c.unwrap_or_else(|| panic!("{} has no {column}", t.name))
        .cells
        .clone()
}

#[test]
fn exports() {
    let dir = std::env::temp_dir().join(format!("source-tally-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Master.xml"), utf16(&masters())).unwrap();
    // the same voucher in two files counts once
    let july = day_book(&(invoice(1, 7, 1) + &invoice(2, 7, 2) + &by_ledger()));
    std::fs::write(dir.join("DayBook.xml"), utf16(&july)).unwrap();
    std::fs::write(dir.join("DayBook2.xml"), day_book(&invoice(2, 7, 2))).unwrap();
    let mut s = open(dir.to_str().unwrap()).unwrap();
    let s = s.as_mut();

    let l = all(s, "ledger");
    assert_eq!(l.rows, 4);
    assert_eq!(at(&l, "name")[0], t("First & Sons"));
    assert_eq!(at(&l, "alias")[0], t("F01"));
    assert_eq!(at(&l, "opening_balance")[0].as_f64(), Some(-1250.5));
    assert_eq!(
        at(&all(s, "party"), "name"),
        [t("First & Sons"), t("Second")]
    );
    let i = all(s, "stock_item");
    assert_eq!(at(&i, "opening_balance")[0].as_f64(), Some(100.0));
    assert_eq!(at(&i, "opening_rate")[0].as_f64(), Some(2.5));

    let v = all(s, "voucher");
    assert_eq!(v.rows, 3);
    assert_eq!(at(&v, "date"), [d(7, 1), d(7, 2), d(7, 5)]);
    assert_eq!(at(&v, "narration")[0], t("by van & rail"));
    assert_eq!(at(&v, "lorryno")[0], t("GJ 1"));
    let sums: Vec<_> = at(&v, "amount")
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert_eq!(sums, [118.0, 118.0, 800.0]);
    // every voucher balances, and no line is counted twice
    let r = s.select("SELECT voucher_id, ROUND(SUM(amount), 2) AS s, COUNT(*) AS n FROM voucher_ledger GROUP BY voucher_id ORDER BY voucher_id", any(), any()).unwrap().table;
    assert!(at(&r, "s").iter().all(|v| v.as_f64() == Some(0.0)));
    assert_eq!(at(&r, "n"), [Value::Int(3), Value::Int(3), Value::Int(2)]);
    let i = all(s, "voucher_item");
    let q: Vec<_> = at(&i, "quantity")
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert_eq!(q, [10.5, 10.5, 8.0]);
    assert_eq!(at(&i, "unit"), [t("Nos"), t("Nos"), t("Box")]);
    assert!(at(&i, "direction").iter().all(|v| *v == t("out")));
    assert_eq!(at(&all(s, "voucher_batch"), "batch"), [t("B-7"), t("B-7")]);
    assert_eq!(
        at(&all(s, "voucher_bill"), "credit_days")[0].as_f64(),
        Some(30.0)
    );
    // the dates of a report
    let day = NaiveDate::from_ymd_opt(2026, 7, 2).unwrap();
    let r = s
        .select(
            "SELECT voucher_number FROM voucher WHERE date BETWEEN :from AND :to",
            day,
            day,
        )
        .unwrap();
    assert_eq!(r.table.rows, 1);
    // one file alone, and one that is something else
    assert!(open(dir.join("DayBook.xml").to_str().unwrap()).is_ok());
    std::fs::write(dir.join("other.xml"), "<a><b>1</b></a>").unwrap();
    assert!(open(dir.join("other.xml").to_str().unwrap()).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A stand-in for Tally: answers what is asked and keeps the questions.
fn stand_in(chunked: bool) -> (u16, Arc<Mutex<Vec<String>>>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = asked.clone();
    std::thread::spawn(move || {
        for c in l.incoming() {
            let mut c = c.unwrap();
            let mut b = Vec::new();
            let mut buf = [0u8; 4096];
            while !b.ends_with(b"</ENVELOPE>") {
                let n = c.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                b.extend_from_slice(&buf[..n]);
            }
            let q = String::from_utf8(b).unwrap();
            let answer = if q.contains("Nobody") {
                "<ENVELOPE><LINEERROR>Could not set &apos;SVCurrentCompany&apos;</LINEERROR></ENVELOPE>".to_string()
            } else if q.contains("List of Accounts") {
                masters()
            } else {
                let m: u32 = q.split("<SVFROMDATE TYPE=\"Date\">2026").nth(1).unwrap()[..2]
                    .parse()
                    .unwrap();
                day_book(&invoice(m, m, 10))
            };
            kept.lock().unwrap().push(q);
            let body = if chunked {
                answer.into_bytes()
            } else {
                utf16(&answer)
            };
            if chunked {
                write!(c, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n").unwrap();
                for p in body.chunks(1000) {
                    write!(c, "{:x}\r\n", p.len()).unwrap();
                    c.write_all(p).unwrap();
                    write!(c, "\r\n").unwrap();
                }
                write!(c, "0\r\n\r\n").unwrap();
            } else {
                write!(
                    c,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                )
                .unwrap();
                c.write_all(&body).unwrap();
            }
            // the line stays open for a while, as Tally's may
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(20));
                drop(c);
            });
        }
    });
    (port, asked)
}
#[test]
fn port() {
    for chunked in [false, true] {
        let (port, asked) = stand_in(chunked);
        let start = std::time::Instant::now();
        let mut s = open(&format!(
            "tally://127.0.0.1:{port}/My%20Works?from=2026-06-15&to=2026-08-20"
        ))
        .unwrap();
        assert!(
            start.elapsed().as_secs() < 5,
            "waited for the line to close"
        );
        let v = all(s.as_mut(), "voucher");
        assert_eq!(at(&v, "date"), [d(6, 10), d(7, 10), d(8, 10)]);
        let q = asked.lock().unwrap();
        assert_eq!(q.len(), 4);
        for q in q.iter() {
            assert!(q.contains("<TALLYREQUEST>Export Data</TALLYREQUEST>"));
            assert!(
                !q.to_lowercase().contains("import") && q.contains("<SVCURRENTCOMPANY>My Works<")
            );
        }
        assert!(
            q[1].contains(">20260615<")
                && q[1].contains(">20260630<")
                && q[3].contains(">20260820<")
        );
        drop(q);
        // a company name cannot turn the question into another one
        let _ = open(&format!("tally://127.0.0.1:{port}/A%3C%2FSVCURRENTCOMPANY%3E%3CTALLYREQUEST%3EImport%20Data?from=2026-07-01&to=2026-07-02"));
        assert!(asked
            .lock()
            .unwrap()
            .iter()
            .all(|q| q.matches("<TALLYREQUEST>").count() == 1));
        let e = open(&format!("tally://127.0.0.1:{port}/Nobody"))
            .err()
            .unwrap();
        assert!(e.to_string().contains("SVCurrentCompany"), "{e}");
    }
    let e = open("tally://127.0.0.1:1/X").err().unwrap();
    assert!(e.to_string().contains("F1"), "{e}");
}
