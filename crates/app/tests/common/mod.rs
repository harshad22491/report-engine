//! A small made-up company, built by hand: 40 days of bills, two of them wrong in the old file.
#![allow(dead_code)]
use app::desk::{local::Local, *};
use chrono::{Days, NaiveDate};
use model::*;
use serde_json::{json, Value as Json};
use std::sync::Arc;

pub fn day(s: &str) -> NaiveDate {
    s.parse().unwrap()
}
pub fn col(alias: &str, column: &str) -> Expr {
    Expr::Col {
        alias: alias.into(),
        column: column.into(),
    }
}
fn column(name: &str, kind: Kind, primary_key: bool, cells: Vec<Value>) -> Column {
    Column {
        name: name.into(),
        kind,
        declared: String::new(),
        primary_key,
        cells,
    }
}
pub const PER_DAY: usize = 3;
/// Bills from 01/07/2026, three a day for 50 days. Every tenth is cancelled.
pub fn database() -> Database {
    let n = 50 * PER_DAY;
    let on = |i: usize| day("2026-07-01") + Days::new((i / PER_DAY) as u64);
    let bills = Table {
        name: "bills".into(),
        rows: n,
        columns: vec![
            column(
                "id",
                Kind::Int,
                true,
                (0..n).map(|i| Value::Int(i as i64 + 1)).collect(),
            ),
            column(
                "bill_no",
                Kind::Text,
                false,
                (0..n)
                    .map(|i| Value::text(format!("B-{:04}", i + 1)))
                    .collect(),
            ),
            column(
                "made_on",
                Kind::Date,
                false,
                (0..n).map(|i| Value::Date(on(i))).collect(),
            ),
            column(
                "party",
                Kind::Int,
                false,
                (0..n).map(|i| Value::Int((i % 7) as i64)).collect(),
            ),
            column(
                "amount",
                Kind::Num,
                false,
                (0..n)
                    .map(|i| Value::Num(100.0 + (i * 37 % 911) as f64 + 0.25))
                    .collect(),
            ),
            column(
                "status",
                Kind::Text,
                false,
                (0..n)
                    .map(|i| Value::text(if i % 10 == 1 { "X" } else { "OK" }))
                    .collect(),
            ),
        ],
    };
    let parties = Table {
        name: "parties".into(),
        rows: 7,
        columns: vec![
            column("code", Kind::Int, true, (0..7).map(Value::Int).collect()),
            column(
                "title",
                Kind::Text,
                false,
                ["Asha", "Bharat", "Chetan", "Deepa", "Esha", "Farid", "Gita"]
                    .iter()
                    .map(Value::text)
                    .collect(),
            ),
        ],
    };
    Database {
        tables: vec![bills, parties],
        declared_links: vec![],
    }
}
pub fn rule() -> RowRule {
    RowRule {
        table: "bills".into(),
        joins: vec![Join {
            alias: "p".into(),
            table: "parties".into(),
            on: vec![("code".into(), col("row", "party"))],
            filter: Pred::True,
            pick: vec![],
            required: false,
        }],
        filter: Pred::Cmp {
            left: Box::new(col("row", "status")),
            op: Op::Ne,
            right: Box::new(Expr::Const(Value::text("X"))),
        },
        group_by: vec![],
        having: Pred::True,
        day: Some(DayRule {
            date: col("row", "made_on"),
            window: Window::Same,
        }),
        order_by: vec![(col("row", "id"), false)],
    }
}
pub const REPORT: &str = "Bills.xlsx / Bills / 1";
pub fn region(db: &Database) -> Region {
    let headings = [
        "DATE", "BILL NO", "PARTY", "AMOUNT", "REMARK", "CARTONS", "ODD",
    ];
    let rows = eval::rows(
        db,
        &rule(),
        &[
            col("row", "made_on"),
            col("row", "bill_no"),
            col("p", "title"),
            col("row", "amount"),
        ],
        Period {
            from: day("2026-07-01"),
            to: day("2026-08-09"),
        },
        &eval::Opts::default(),
    )
    .unwrap();
    let n = rows.len();
    let records = rows
        .into_iter()
        .enumerate()
        .map(|(i, r)| {
            let mut v = r.values;
            if i == 20 {
                v[3] = Value::Num(999.0); // a typing mistake
            }
            v.push(if i % 3 == 0 {
                Value::text("urgent")
            } else {
                Value::Null
            });
            v.push(Value::Int((i % 5) as i64 + 1));
            v.push(Value::Int((i * i % 13) as i64));
            Record {
                cells: v
                    .into_iter()
                    .enumerate()
                    .map(|(c, value)| Cell {
                        value,
                        at: format!("Bills!{}{}", (b'A' + c as u8) as char, i + 2),
                        formula: false,
                    })
                    .collect(),
            }
        })
        .collect();
    assert!(n > 100);
    Region {
        id: REPORT.into(),
        workbook: "Bills.xlsx".into(),
        layout: Layout::List,
        fields: headings
            .iter()
            .enumerate()
            .map(|(i, h)| Field {
                heading: h.to_string(),
                letter: ((b'A' + i as u8) as char).to_string(),
                decimals: (*h == "AMOUNT").then_some(2),
                ..Field::default()
            })
            .collect(),
        rows: records,
    }
}
pub fn finding() -> Finding {
    let score = |held: usize, right: usize| Score {
        cells: 81,
        matched: 81,
        held_cells: held,
        held_matched: right,
        ..Score::default()
    };
    let f = |heading: &str, source: Source, confidence: f64, score: Score| FieldFinding {
        heading: heading.into(),
        source,
        confidence,
        score,
        explain: format!("About {heading}."),
    };
    let typed = || Source::Typed {
        why: "nothing fits".into(),
    };
    Finding {
        region: REPORT.into(),
        rowset: Some(rule()),
        fields: vec![
            f(
                "DATE",
                Source::Rule(col("row", "made_on")),
                0.99,
                score(27, 27),
            ),
            f(
                "BILL NO",
                Source::Rule(col("row", "bill_no")),
                0.99,
                score(27, 27),
            ),
            f(
                "PARTY",
                Source::Rule(col("p", "title")),
                0.97,
                score(27, 27),
            ),
            // Right often, but not often enough to be used without a person.
            f(
                "AMOUNT",
                Source::Rule(col("row", "amount")),
                0.8,
                score(27, 26),
            ),
            f("REMARK", typed(), 0.9, Score::default()),
            f("CARTONS", typed(), 0.9, Score::default()),
            f(
                "ODD",
                Source::Unsure {
                    best: Some(col("row", "id")),
                    why: "fits 8% only".into(),
                },
                0.1,
                score(27, 2),
            ),
        ],
        mistakes: vec![Mistake {
            at: "Bills!D22".into(),
            heading: "AMOUNT".into(),
            in_book: Value::Num(999.0),
            expected: Value::Num(914.25),
            kind: MistakeKind::Typo,
            explain: "=The bill says 914.25.".into(),
            confidence: 0.9,
        }],
        score: Score {
            rows: 108,
            rows_found: 108,
            rows_extra: 0,
            ..score(108, 108)
        },
        sql: None,
    }
}
pub fn boss() -> Actor {
    Actor {
        name: "Boss".into(),
        admin: true,
    }
}
pub fn clerk() -> Actor {
    Actor {
        name: "Clerk".into(),
        admin: false,
    }
}
pub fn at(d: &str) -> Now {
    Now {
        at: format!("{d}T06:00:00Z").parse().unwrap(),
        today: day(d),
    }
}
pub struct Office {
    pub desk: Desk<store::Memory>,
    pub engine: Local,
}
impl Office {
    pub fn new() -> Self {
        let db = database();
        let region = region(&db);
        let mut o = Office {
            desk: Desk::new(store::Memory::default()),
            engine: Local {
                db: Arc::new(db),
                regions: [(REPORT.to_string(), Arc::new(region))].into(),
                ..Local::default()
            },
        };
        let db = o.engine.db.clone();
        o.desk
            .install(
                &mut o.engine,
                &boss(),
                at("2026-08-10"),
                &db,
                vec![finding()],
                Come::Search,
                |_| {},
            )
            .unwrap();
        o
    }
    pub fn ask(&mut self, who: &Actor, on: &str, method: &str, mut a: Json) -> Answer<Json> {
        a["report"] = json!(REPORT);
        match self.desk.call(&mut self.engine, who, at(on), method, &a)? {
            Reply::Json(j) => Ok(j),
            Reply::File(f) => Ok(
                json!({"name": f.name, "size": f.bytes.len(), "text": String::from_utf8_lossy(&f.bytes)}),
            ),
        }
    }
}
pub fn old_workbook(region: &Region) -> Vec<u8> {
    let mut w = rust_xlsxwriter::Workbook::new();
    let days = rust_xlsxwriter::Format::new().set_num_format("dd/mm/yyyy");
    let s = w.add_worksheet();
    s.set_name("Bills").unwrap();
    for (c, f) in region.fields.iter().enumerate() {
        s.write(0, c as u16, &f.heading).unwrap();
    }
    for (r, x) in region.rows.iter().enumerate() {
        for (c, x) in x.cells.iter().enumerate() {
            let (r, c) = (r as u32 + 1, c as u16);
            match &x.value {
                Value::Null => {}
                Value::Date(d) => {
                    let n = (*d - day("1899-12-30")).num_days() as f64;
                    s.write_with_format(r, c, n, &days).unwrap();
                }
                Value::Text(t) => {
                    s.write(r, c, t.to_string()).unwrap();
                }
                v => {
                    s.write(r, c, v.as_f64().unwrap()).unwrap();
                }
            }
        }
    }
    w.save_to_buffer().unwrap()
}
