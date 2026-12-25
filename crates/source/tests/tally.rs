//! Tally: a file and the program's port, both made up here while the test runs.
use chrono::NaiveDate;
use model::{Table, Value};
use source::tally::{companies, copy, Changes};
use source::{open, Address, Source};
use std::io::{Read, Write};
use std::path::PathBuf;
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
    format!("<ENVELOPE><DESC><CMPINFO><LEDGER>4</LEDGER><VOUCHER>3</VOUCHER></CMPINFO></DESC><BODY><IMPORTDATA><REQUESTDATA>{vouchers}</REQUESTDATA></IMPORTDATA></BODY></ENVELOPE>")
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
    // the same voucher in two files counts once, and a count of vouchers is none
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
    // the order of files does not matter, the state does: the later one of an altered voucher counts
    let state = |alter: u32, more: &str| {
        let v = format!("<TALLYMESSAGE><VOUCHER><DATE>20260703</DATE><GUID>w-1</GUID><ALTERID> {alter}</ALTERID><VOUCHERTYPENAME>Receipt</VOUCHERTYPENAME>{more}</VOUCHER></TALLYMESSAGE>");
        day_book(&v)
    };
    std::fs::write(
        dir.join("a.xml"),
        state(9, "<ISCANCELLED>Yes</ISCANCELLED>"),
    )
    .unwrap();
    std::fs::write(dir.join("b.xml"), state(4, "<ISCANCELLED>No</ISCANCELLED>")).unwrap();
    let mut two = open(dir.to_str().unwrap()).unwrap();
    let v = all(two.as_mut(), "voucher");
    assert_eq!(v.rows, 4);
    let c = at(&v, "is_cancelled");
    assert_eq!(c.iter().filter(|c| **c == t("Yes")).count(), 1);
    assert_eq!(c.iter().filter(|c| **c == t("No")).count(), 3);
    // the usual tables are there though nothing stands in them, so a SELECT never breaks on an empty month
    assert_eq!(all(two.as_mut(), "voucher_cost").rows, 0);
    assert_eq!(all(two.as_mut(), "voucher_optional").rows, 0);
    // another company's export in the same folder, and one that was cut off
    let of = |c: &str| {
        state(1, "").replacen("<BODY>", &format!("<BODY><REQUESTDESC><STATICVARIABLES><SVCURRENTCOMPANY>{c}</SVCURRENTCOMPANY></STATICVARIABLES></REQUESTDESC>"), 1)
    };
    std::fs::write(dir.join("a.xml"), of("One &amp; Co")).unwrap();
    std::fs::write(dir.join("b.xml"), of("Two")).unwrap();
    let e = open(dir.to_str().unwrap()).err().unwrap().to_string();
    assert!(e.contains("“Two”") && e.contains("“One & Co”"), "{e}");
    std::fs::remove_file(dir.join("a.xml")).unwrap();
    std::fs::write(dir.join("b.xml"), &of("Two")[..330]).unwrap();
    let e = open(dir.to_str().unwrap()).err().unwrap().to_string();
    assert!(e.contains("breaks off"), "{e}");
    std::fs::remove_file(dir.join("b.xml")).unwrap();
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

/// How the stand-in misbehaves.
#[derive(Clone, Copy, PartialEq)]
enum Mood {
    Well,
    /// Says 200 and gives half the text.
    Cut,
    /// Gives a proper answer without the last object, as if there were no more.
    Short,
    /// Somebody left a message box open.
    Mute,
    /// The company is closed after the list of companies was given.
    Closes,
}
#[derive(Clone)]
struct One {
    kind: &'static str,
    guid: String,
    alter: i64,
    inside: String,
}
struct Books {
    name: String,
    guid: String,
    from: String,
    vouchers: i64,
    masters: i64,
    objects: Vec<One>,
}
struct Desk {
    open: Vec<Books>,
    mood: Mood,
    chunked: bool,
    asked: Vec<String>,
}
impl Desk {
    fn answer(&mut self, q: &str) -> String {
        let between = |a: &str, b: &str| {
            let s = q.split(a).nth(1)?;
            Some(s.split(b).next()?.to_string())
        };
        let kind = between("ISMODIFY=\"No\"><TYPE>", "<").unwrap();
        let mut out = String::new();
        let mut one = |tag: &str, n: &str| {
            out.push_str(&format!(
                "<{tag} NAME=\"\" RESERVEDNAME=\"\">{n}</{tag}>\r\n"
            ))
        };
        if kind == "Company" {
            for b in &self.open {
                let v = match b.vouchers {
                    0 => String::new(),
                    n => format!("<ALTVCHID TYPE=\"Number\"> {n}</ALTVCHID>"),
                };
                one("COMPANY", &format!("<NAME TYPE=\"String\">{}</NAME><GUID TYPE=\"String\">{}</GUID><BOOKSFROM TYPE=\"Date\">{}</BOOKSFROM><LASTVOUCHERDATE TYPE=\"Date\">20260705</LASTVOUCHERDATE>{v}<ALTMSTID TYPE=\"Number\"> {}</ALTMSTID>", b.name.replace('&', "&amp;"), b.guid, b.from, b.masters));
            }
            if self.mood == Mood::Closes {
                self.open.clear();
            }
        } else {
            // a company that is not open gives no error, only nothing
            let name = between("<SVCURRENTCOMPANY>", "<")
                .unwrap()
                .replace("&amp;", "&");
            let limit =
                |s: &str| between(s, " AND").and_then(|s| s.split('<').next()?.parse::<i64>().ok());
            let (over, upto) = (
                limit("$AlterID &gt; ").unwrap_or(-1),
                limit("$AlterID &lt;= ").unwrap_or(i64::MAX),
            );
            let here = self
                .open
                .iter()
                .filter(|b| b.name.eq_ignore_ascii_case(&name))
                .flat_map(|b| &b.objects);
            let mut hits: Vec<&One> = here
                .filter(|o| o.kind.eq_ignore_ascii_case(&kind) && o.alter > over && o.alter <= upto)
                .collect();
            if self.mood == Mood::Short && kind == "Voucher" && q.contains("LEDGERENTRIES") {
                hits.pop();
            }
            for o in hits {
                one(
                    &o.kind.to_uppercase(),
                    &format!(
                        "<GUID>{}</GUID><ALTERID TYPE=\"Number\"> {}</ALTERID>{}",
                        o.guid, o.alter, o.inside
                    ),
                );
            }
        }
        let all = format!("<ENVELOPE>\r\n <HEADER><VERSION>1</VERSION><STATUS>1</STATUS></HEADER><BODY><DESC><CMPINFO><COMPANY>0</COMPANY><LEDGER>7</LEDGER><VOUCHER>7</VOUCHER></CMPINFO></DESC><DATA><COLLECTION>{out}</COLLECTION></DATA></BODY></ENVELOPE>\r\n");
        match self.mood {
            Mood::Cut => all[..all.len() / 2].to_string(),
            _ => all,
        }
    }
}
/// A stand-in for Tally: one question at a time, UTF-16 both ways, and it keeps every question.
fn stand_in(open: Vec<Books>) -> (Address, Arc<Mutex<Desk>>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let desk = Arc::new(Mutex::new(Desk {
        open,
        mood: Mood::Well,
        chunked: false,
        asked: vec![],
    }));
    let kept = desk.clone();
    std::thread::spawn(move || {
        for c in l.incoming() {
            let mut c = c.unwrap();
            let mut b = Vec::new();
            let mut buf = [0u8; 4096];
            let end = |b: &[u8]| {
                let at = b.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
                let head = String::from_utf8(b[..at].to_vec()).unwrap();
                assert!(head.contains("charset=utf-16"), "{head}");
                let n = head.split("Content-Length: ").nth(1)?.split("\r").next()?;
                (b.len() == at + n.parse::<usize>().ok()?).then_some(at)
            };
            let at = loop {
                let n = c.read(&mut buf).unwrap();
                b.extend_from_slice(&buf[..n]);
                match end(&b) {
                    Some(at) => break at,
                    None => assert!(n > 0, "the question broke off"),
                }
            };
            assert_eq!(b[at..at + 2], [0xFF, 0xFE]);
            let units: Vec<u16> = b[at + 2..]
                .chunks(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let q = String::from_utf16(&units).unwrap();
            let mut d = kept.lock().unwrap();
            d.asked.push(q.clone());
            if d.mood == Mood::Mute {
                std::mem::forget(c);
                continue;
            }
            let body: Vec<u8> = d
                .answer(&q)
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            if d.chunked {
                write!(c, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n").unwrap();
                for p in body.chunks(1001) {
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
            // the line stays open, as Tally's may
            std::mem::forget(c);
        }
    });
    let a = Address::parse(&format!("tally://127.0.0.1:{port}")).unwrap();
    (a, desk)
}
fn master(kind: &'static str, no: i64, inside: &str) -> One {
    One {
        kind,
        guid: format!("{}-m{no:07x}", "0".repeat(36)),
        alter: no,
        inside: inside.into(),
    }
}
/// A sale of `n` pieces at 10 on a day of July, two godowns and two cost categories.
fn sale(no: i64, alter: i64, day: u32, n: i64, more: &str) -> One {
    let v = n * 10;
    One {
        kind: "Voucher",
        guid: format!("{}-{no:08x}", "0".repeat(36)),
        alter,
        inside: format!(
            "<DATE TYPE=\"Date\">202607{day:02}</DATE><MASTERID TYPE=\"Number\"> {no}</MASTERID><VOUCHERTYPENAME>Tax Invoice</VOUCHERTYPENAME><VOUCHERNUMBER>{no}</VOUCHERNUMBER><PARTYLEDGERNAME>\u{90b}\u{937}\u{93f} Traders</PARTYLEDGERNAME>\
             <REFERENCE TYPE=\"String\">&#4; Not Applicable</REFERENCE>{more}<ISDELETED>No</ISDELETED>\
             <ALLINVENTORYENTRIES.LIST>     </ALLINVENTORYENTRIES.LIST>\
             <ALLLEDGERENTRIES.LIST><LEDGERNAME>\u{90b}\u{937}\u{93f} Traders</LEDGERNAME><ISDEEMEDPOSITIVE>Yes</ISDEEMEDPOSITIVE><AMOUNT>-{v}.00</AMOUNT><BILLALLOCATIONS.LIST><BILLDATE>202607{day:02}</BILLDATE><NAME>{no}</NAME><BILLCREDITPERIOD JD=\"1\" P=\"1 Months\">1 Months</BILLCREDITPERIOD><BILLTYPE>New Ref</BILLTYPE><AMOUNT>-{v}.00</AMOUNT></BILLALLOCATIONS.LIST></ALLLEDGERENTRIES.LIST>\
             <ALLLEDGERENTRIES.LIST><LEDGERNAME>Sales</LEDGERNAME><ISDEEMEDPOSITIVE>No</ISDEEMEDPOSITIVE><AMOUNT>{v}.00</AMOUNT>\
             <CATEGORYALLOCATIONS.LIST><CATEGORY>Region</CATEGORY><COSTCENTREALLOCATIONS.LIST><NAME>West</NAME><AMOUNT>{v}.00</AMOUNT></COSTCENTREALLOCATIONS.LIST></CATEGORYALLOCATIONS.LIST>\
             <CATEGORYALLOCATIONS.LIST><CATEGORY>Staff</CATEGORY><COSTCENTREALLOCATIONS.LIST><NAME>Asha</NAME><AMOUNT>{v}.00</AMOUNT></COSTCENTREALLOCATIONS.LIST></CATEGORYALLOCATIONS.LIST>\
             <INVENTORYALLOCATIONS.LIST><STOCKITEMNAME>Bolt</STOCKITEMNAME><ISDEEMEDPOSITIVE>No</ISDEEMEDPOSITIVE><RATE>10.00/Nos</RATE><AMOUNT>{v}.00</AMOUNT><ACTUALQTY> {n} Nos =  1 Box</ACTUALQTY>\
             <BATCHALLOCATIONS.LIST><GODOWNNAME>Main Location</GODOWNNAME><BATCHNAME>B1</BATCHNAME><AMOUNT>10.00</AMOUNT><ACTUALQTY> 1 Nos</ACTUALQTY></BATCHALLOCATIONS.LIST>\
             <BATCHALLOCATIONS.LIST><GODOWNNAME>Yard</GODOWNNAME><BATCHNAME>&#4; Not Applicable</BATCHNAME><AMOUNT>{}.00</AMOUNT><ACTUALQTY> {} Nos</ACTUALQTY></BATCHALLOCATIONS.LIST></INVENTORYALLOCATIONS.LIST></ALLLEDGERENTRIES.LIST>",
            v - 10,
            n - 1
        ),
    }
}
fn trading(name: &str) -> Books {
    let named = |n: &str, more: &str| format!("<NAME>{n}</NAME>{more}");
    let mut objects = vec![
        master("Group", 1, &named("Sundry Debtors", "<PARENT>&#4; Primary</PARENT>")),
        master("Ledger", 2, &named("\u{90b}\u{937}\u{93f} Traders", "<PARENT>Sundry Debtors</PARENT><OPENINGBALANCE>-500.00</OPENINGBALANCE><BILLALLOCATIONS.LIST><NAME>OLD-1</NAME><BILLDATE>20260301</BILLDATE><BILLCREDITPERIOD>45 Days</BILLCREDITPERIOD><OPENINGBALANCE>-500.00</OPENINGBALANCE></BILLALLOCATIONS.LIST>")),
        master("Ledger", 3, &named("Sales", "<PARENT>Sales Accounts</PARENT>")),
        master("VoucherType", 4, &named("Sales", "<PARENT>Sales</PARENT>")),
        master("VoucherType", 5, &named("Tax Invoice", "<PARENT>Sales</PARENT>")),
        master("StockItem", 5, &named("Bolt", "<BASEUNITS>Nos</BASEUNITS><OPENINGBALANCE> 12 Nos</OPENINGBALANCE><OPENINGVALUE>-120.00</OPENINGVALUE>\
            <HSNDETAILS.LIST><APPLICABLEFROM>20250901</APPLICABLEFROM><HSNCODE>7318</HSNCODE><HSN>Bolts</HSN></HSNDETAILS.LIST><HSNDETAILS.LIST><APPLICABLEFROM>20170701</APPLICABLEFROM><HSNCODE>73</HSNCODE></HSNDETAILS.LIST>\
            <GSTDETAILS.LIST><APPLICABLEFROM>20170701</APPLICABLEFROM><TAXABILITY>Taxable</TAXABILITY><STATEWISEDETAILS.LIST><STATENAME>&#4; Any</STATENAME><RATEDETAILS.LIST><GSTRATEDUTYHEAD>IGST</GSTRATEDUTYHEAD><GSTRATE> 18</GSTRATE></RATEDETAILS.LIST></STATEWISEDETAILS.LIST></GSTDETAILS.LIST>")),
        master("Godown", 6, &named("Main Location", "<PARENT>&#4; Primary</PARENT>")),
    ];
    // enough for more than one question
    objects.extend((1..=120).map(|n| sale(n, n, 1 + n as u32 % 5, 1 + n, "")));
    Books {
        name: name.into(),
        guid: "0".repeat(36),
        from: "20260401".into(),
        vouchers: 120,
        masters: 6,
        objects,
    }
}
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("source-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
fn figure(s: &mut dyn Source, sql: &str) -> Vec<Value> {
    let r = s.select(sql, any(), any()).unwrap().table;
    r.columns.iter().map(|c| c.cells[0].clone()).collect()
}
fn nums(s: &mut dyn Source, sql: &str) -> Vec<f64> {
    let r = figure(s, sql);
    r.iter().map(|v| v.as_f64().unwrap_or(f64::NAN)).collect()
}

/// A first reading, and the days after it: only what changed is asked for, and what was deleted goes.
#[test]
fn days_after() {
    let dir = folder("tally-days");
    let (mut a, desk) = stand_in(vec![trading("My & Works")]);
    a.database = "my & works ".into();
    let (kept, out) = (dir.join("kept.db"), dir.join("out.db"));
    let read = || -> Result<Changes, source::Error> {
        let _ = std::fs::remove_file(&out);
        copy(&a, &kept, &out, false, &mut |_| true)
    };
    let c = read().unwrap();
    assert_eq!(
        (c.all, c.vouchers, c.new, c.altered, c.gone),
        (true, 120, 120, 0, 0)
    );
    let mut s = open(out.to_str().unwrap()).unwrap();
    let s1 = s.as_mut();
    // 2..=121 pieces at 10
    assert_eq!(
        nums(
            s1,
            "SELECT SUM(debit), SUM(credit), SUM(amount), COUNT(*) FROM voucher_ledger"
        ),
        [73800.0, 73800.0, 0.0, 240.0]
    );
    assert_eq!(
        nums(
            s1,
            "SELECT SUM(quantity), SUM(amount), COUNT(*) FROM voucher_item WHERE direction = 'out'"
        ),
        [7380.0, 73800.0, 120.0]
    );
    assert_eq!(
        nums(
            s1,
            "SELECT SUM(quantity) FROM voucher_batch WHERE godown = 'Yard' AND batch IS NULL"
        ),
        [7260.0]
    );
    assert_eq!(nums(s1, "SELECT SUM(amount) FROM voucher_cost WHERE category = 'Staff' AND cost_centre = 'Asha'"), [73800.0]);
    assert_eq!(
        nums(s1, "SELECT SUM(amount), SUM(debit) FROM opening_bill"),
        [-500.0, 500.0]
    );
    let first = figure(s1, "SELECT voucher_id, voucher_class, affects_accounts, party, reference, is_cancelled FROM voucher ORDER BY voucher_id");
    assert_eq!(
        first,
        [
            Value::Int(1),
            t("Sales"),
            t("Yes"),
            t("\u{90b}\u{937}\u{93f} Traders"),
            Value::Null,
            t("No")
        ]
    );
    assert_eq!(
        figure(s1, "SELECT due_date FROM voucher_bill ORDER BY voucher_id"),
        [d(8, 2)]
    );
    assert_eq!(
        figure(s1, "SELECT name FROM party"),
        [t("\u{90b}\u{937}\u{93f} Traders")]
    );
    drop(s);

    // nothing happened: only the companies are asked for, before and after
    desk.lock().unwrap().asked.clear();
    let c = read().unwrap();
    assert_eq!(
        (c.all, c.vouchers, c.new + c.altered + c.gone + c.masters),
        (false, 120, 0)
    );
    assert_eq!(desk.lock().unwrap().asked.len(), 2);

    // a day's work: one new, one altered and moved, one cancelled, one made optional, one deleted
    {
        let mut desk = desk.lock().unwrap();
        desk.asked.clear();
        let b = &mut desk.open[0];
        b.objects
            .retain(|o| o.kind != "Voucher" || ![7, 8, 9, 10].contains(&o.alter));
        b.objects.extend([
            sale(121, 121, 6, 5, ""),
            sale(7, 122, 5, 100, ""),
            sale(9, 125, 5, 1, "<ISOPTIONAL>Yes</ISOPTIONAL>"),
        ]);
        let mut gone = sale(
            8,
            123,
            4,
            1,
            "<ISCANCELLED TYPE=\"Logical\">Yes</ISCANCELLED>",
        );
        gone.inside = gone.inside.split("<ALLINV").next().unwrap().into();
        b.objects.push(gone);
        b.vouchers = 127;
    }
    let c = read().unwrap();
    assert_eq!(
        (c.vouchers, c.new, c.altered, c.gone, c.masters),
        (120, 1, 3, 1, 0)
    );
    let days: Vec<String> = c.days.iter().map(|d| d.to_string()).collect();
    assert_eq!(
        days,
        [
            "2026-07-01",
            "2026-07-03",
            "2026-07-04",
            "2026-07-05",
            "2026-07-06"
        ]
    );
    // only the count, the four and nothing of the masters
    let asked = desk.lock().unwrap().asked.clone();
    assert_eq!(
        asked
            .iter()
            .filter(|q| q.contains("ALLLEDGERENTRIES"))
            .count(),
        1
    );
    assert!(!asked.iter().any(|q| q.contains("<TYPE>Ledger</TYPE>")));
    let mut s = open(out.to_str().unwrap()).unwrap();
    let s = s.as_mut();
    // 8 + 9 + 10 + 11 pieces left, 5 + 100 came
    assert_eq!(
        nums(s, "SELECT SUM(debit), SUM(amount) FROM voucher_ledger"),
        [73800.0 - 380.0 + 1050.0, 0.0]
    );
    assert_eq!(
        figure(
            s,
            "SELECT is_cancelled, amount FROM voucher WHERE voucher_id = 8"
        ),
        [t("Yes"), Value::Num(0.0)]
    );
    assert_eq!(
        nums(
            s,
            "SELECT COUNT(*) FROM voucher WHERE voucher_id IN (9, 10)"
        ),
        [0.0]
    );
    assert_eq!(
        nums(s, "SELECT COUNT(*), SUM(amount) FROM voucher_optional"),
        [1.0, 10.0]
    );
    assert_eq!(
        figure(s, "SELECT date FROM voucher WHERE voucher_id = 7"),
        [d(7, 5)]
    );

    // numbers that Tally changed without a word are seen when anything else happened
    {
        let mut desk = desk.lock().unwrap();
        let b = &mut desk.open[0];
        let v = b.objects.iter_mut().find(|o| o.alter == 20).unwrap();
        v.inside = v
            .inside
            .replace("<VOUCHERNUMBER>20<", "<VOUCHERNUMBER>A/20<");
        b.objects.push(sale(130, 130, 6, 1, ""));
        b.vouchers = 130;
    }
    let c = read().unwrap();
    assert_eq!((c.new, c.altered), (1, 1));
    // a backup was restored: everything is read again
    desk.lock().unwrap().open = vec![trading("My & Works")];
    let c = read().unwrap();
    assert_eq!((c.all, c.vouchers, c.new), (true, 120, 120));
    for q in &desk.lock().unwrap().asked {
        only_a_question(q);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
/// Export of a collection, and no word that could change the books.
fn only_a_question(q: &str) {
    assert_eq!(q.matches("<TALLYREQUEST>").count(), 1, "{q}");
    assert!(
        q.contains("<TALLYREQUEST>Export</TALLYREQUEST><TYPE>Collection</TYPE>"),
        "{q}"
    );
    let low = q.to_lowercase();
    assert!(
        !low.contains("<importdata") && !low.contains("<tallymessage") && !low.contains("execute"),
        "{q}"
    );
}

/// Everything that can stand between this program and the books, each with a sentence a person can act on.
#[test]
fn what_goes_wrong() {
    let dir = folder("tally-wrong");
    let (kept, out) = (dir.join("kept.db"), dir.join("out.db"));
    let (mut a, desk) = stand_in(vec![trading("My & Works")]);
    let read = |a: &Address| {
        let _ = std::fs::remove_file(&out);
        copy(a, &kept, &out, false, &mut |_| true).map_err(|e| e.to_string())
    };
    let says = |a: &Address, what: &[&str]| {
        let e = read(a).unwrap_err();
        assert!(what.iter().all(|w| e.contains(w)), "{e}");
    };
    // broken off, or short without a word: nothing is taken for complete
    desk.lock().unwrap().mood = Mood::Cut;
    says(&a, &["broke off"]);
    desk.lock().unwrap().mood = Mood::Short;
    says(&a, &["counts other vouchers than it gives"]);
    // closed in the middle: nothing is taken for deleted
    desk.lock().unwrap().mood = Mood::Well;
    assert_eq!(read(&a).unwrap().vouchers, 120);
    {
        let mut d = desk.lock().unwrap();
        (d.mood, d.open[0].vouchers) = (Mood::Closes, 121);
    }
    says(&a, &["is not open in Tally now"]);
    // nothing open, another one open, several open, two of one name
    says(&a, &["no company is open"]);
    {
        let mut d = desk.lock().unwrap();
        d.mood = Mood::Well;
        d.open = vec![trading("Other")];
        d.open[0].guid = "1".repeat(36);
    }
    a.database = "My & Works".into();
    says(&a, &["“My & Works” is not open in Tally", "“Other” is"]);
    a.database.clear();
    says(
        &a,
        &[
            "“Other” in Tally is not the set of books",
            "“My & Works”, from 01/04/2026",
        ],
    );
    desk.lock().unwrap().open.push(trading("My & Works"));
    says(&a, &["several companies", "“Other”, “My & Works”"]);
    assert_eq!(companies(&a).unwrap().len(), 2);
    a.database = "My & Works".into();
    assert_eq!(read(&a).unwrap().vouchers, 120);
    // the year was split: the same name and GUID, other books
    desk.lock().unwrap().open[1].from = "20270401".into();
    says(&a, &["not the set of books"]);
    // a name cannot turn the question into another one
    a.database = "A</SVCURRENTCOMPANY><TALLYREQUEST>Import".into();
    says(&a, &["is not open"]);
    for q in &desk.lock().unwrap().asked {
        only_a_question(q);
    }
    // nobody there, and somebody else there
    let e = open("tally://127.0.0.1:1/X").err().unwrap().to_string();
    assert!(e.contains("Is Tally open") && e.contains("F1"), "{e}");
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut c = l.accept().unwrap().0;
        let wait = std::time::Duration::from_millis(200);
        c.set_read_timeout(Some(wait)).unwrap();
        while c.read(&mut [0u8; 9000]).is_ok_and(|n| n > 0) {}
        let _ = c.write_all(b"SSH-2.0-x\r\n");
        std::thread::sleep(std::time::Duration::from_millis(300));
    });
    let e = open(&format!("tally://127.0.0.1:{port}/X"))
        .err()
        .unwrap()
        .to_string();
    assert!(e.contains("is not Tally"), "{e}");
    std::fs::remove_dir_all(&dir).unwrap();
}
/// Stopped on the way, the next reading goes on; an answer in chunks is the same as one in a piece.
#[test]
fn goes_on() {
    let dir = folder("tally-on");
    let (a, desk) = stand_in(vec![trading("Works")]);
    desk.lock().unwrap().chunked = true;
    let mut told = 0;
    let r = copy(&a, &dir.join("k.db"), &dir.join("o.db"), false, &mut |s| {
        told += usize::from(s.starts_with("vouchers: "));
        told < 2
    });
    assert_eq!(r, Err(source::Error::Stopped));
    let c = copy(&a, &dir.join("k.db"), &dir.join("o.db"), false, &mut |_| {
        true
    })
    .unwrap();
    assert!(c.all && c.vouchers == 120 && c.new == 70, "{c:?}");
    // straight into memory
    let mut s = open(&format!("tally://127.0.0.1:{}/Works", a.port.unwrap())).unwrap();
    assert_eq!(nums(s.as_mut(), "SELECT COUNT(*) FROM voucher"), [120.0]);
    std::fs::remove_dir_all(&dir).unwrap();
}
/// A message box on Tally's screen: it takes the question and says nothing.
#[test]
#[ignore = "waits 20 seconds"]
fn says_nothing() {
    let (a, desk) = stand_in(vec![trading("Works")]);
    desk.lock().unwrap().mood = Mood::Mute;
    let e = companies(&a).unwrap_err().to_string();
    assert!(
        e.contains("does not answer") && e.contains("look at Tally"),
        "{e}"
    );
}
