//! Shapes old and wide databases come in, made up afresh for every test: keys as long texts with zeros in
//! front, a client code in every table, codes written with something extra in the workbook, lists that hold a
//! part of the rows only, blocks per day. Values come from a counter, so nothing here is anybody's data.
use chrono::{Datelike, Days, NaiveDate};
use model::*;

struct Dice(u64);
impl Dice {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) % n as u64) as usize
    }
}
fn t(s: impl AsRef<str>) -> Value {
    Value::text(s)
}
fn i(x: usize) -> Value {
    Value::Int(x as i64)
}
fn n(x: f64) -> Value {
    Value::Num(x)
}
fn day(d: usize) -> NaiveDate {
    NaiveDate::from_ymd_opt(2031, 1, 1).unwrap() + Days::new(d as u64)
}
fn word(mut n: usize) -> String {
    let mut s = String::new();
    n = n * 7919 + 101;
    for k in 0..6 {
        let set: &[u8] = if k % 2 == 0 {
            b"bdfgklmnprst"
        } else {
            b"aeiou"
        };
        s.push(set[n % set.len()] as char);
        n = n / set.len() + 13 * k;
    }
    s
}
fn table(name: &str, cols: &[(&str, Kind)], rows: Vec<Vec<Value>>) -> Table {
    Table {
        name: name.into(),
        rows: rows.len(),
        columns: cols
            .iter()
            .enumerate()
            .map(|(c, (n, k))| Column {
                name: (*n).into(),
                kind: *k,
                cells: rows.iter().map(|r| r[c].clone()).collect(),
                ..Default::default()
            })
            .collect(),
    }
}
fn region(id: &str, heads: &[&str], sheet: &str, rows: &[Vec<Value>]) -> Region {
    Region {
        id: id.into(),
        workbook: "W".into(),
        fields: heads
            .iter()
            .enumerate()
            .map(|(c, h)| Field {
                heading: (*h).into(),
                letter: ((b'A' + c as u8) as char).to_string(),
                decimals: rows
                    .iter()
                    .any(|r| matches!(r[c], Value::Num(x) if x.fract() != 0.0))
                    .then_some(2),
                ..Default::default()
            })
            .collect(),
        rows: rows
            .iter()
            .enumerate()
            .map(|(r, v)| Record {
                cells: v
                    .iter()
                    .enumerate()
                    .map(|(c, v)| Cell {
                        value: v.clone(),
                        at: format!("{sheet}!{}{}", (b'A' + c as u8) as char, r + 2),
                        formula: false,
                    })
                    .collect(),
            })
            .collect(),
        ..Default::default()
    }
}
fn search(db: &Database, r: &[Region], minutes: Option<f64>) -> Vec<Finding> {
    let opts = find::Opts {
        verbose: std::env::var("SHOW").is_ok(),
        minutes,
    };
    find::find(db, r, &opts, &|_, _| {})
}
fn ruled(f: &Finding, but: &[&str]) {
    for x in f
        .fields
        .iter()
        .filter(|x| !but.contains(&x.heading.as_str()))
    {
        assert!(
            matches!(x.source, Source::Rule(_)),
            "{}: {} {}",
            x.heading,
            find::name_of(&x.source),
            x.explain
        );
    }
}

struct Job {
    no: usize,
    part: usize,
    who: usize,
    plant: usize,
    day: usize,
    due: usize,
    qty: usize,
    shut: bool,
}
struct Shop {
    db: Database,
    jobs: Vec<Job>,
    /// job, day, good, bad, taken back
    done: Vec<(usize, usize, usize, usize, bool)>,
    price: Vec<f64>,
}
const TITLE: &str = "M/S ";
fn shop() -> Shop {
    use Kind::*;
    let mut d = Dice(77);
    let client = t("300");
    let price: Vec<f64> = (0..90)
        .map(|_| (900 + d.next(90_000)) as f64 / 100.0)
        .collect();
    let jobs: Vec<Job> = (0..1600)
        .map(|k| {
            let day = k / 9;
            Job {
                no: 4_100_000 + k,
                part: d.next(90),
                who: d.next(40),
                plant: d.next(3),
                day,
                due: day + 5 + d.next(30),
                qty: 10 + d.next(400),
                shut: d.next(9) == 0,
            }
        })
        .collect();
    let mut done = vec![];
    for (k, j) in jobs.iter().enumerate() {
        for _ in 0..d.next(5) {
            let on = j.day + d.next(12);
            done.push((k, on, 1 + d.next(j.qty / 2), d.next(6), d.next(7) == 0));
        }
    }
    let long = |x: usize| t(format!("{x:012}"));
    let part = |x: usize| t(format!("{:018}", 70_000 + x));
    let mut tables = vec![
        table(
            "JOBH",
            &[
                ("CLX", Text),
                ("JOB", Text),
                ("OBX", Text),
                ("PAX", Text),
                ("BUY", Text),
                ("PLT", Text),
                ("DFR", DateTime),
                ("DTO", DateTime),
                ("QUA", Num),
                ("STA", Text),
            ],
            jobs.iter()
                .map(|j| {
                    vec![
                        client.clone(),
                        long(j.no),
                        t(format!("OR{:012}", j.no)),
                        part(j.part),
                        t(format!("{:010}", 200 + j.who)),
                        t(format!("{}", 1100 + j.plant * 100)),
                        Value::DateTime(day(j.day).and_hms_opt(0, 0, 0).unwrap()),
                        Value::DateTime(day(j.due).and_hms_opt(0, 0, 0).unwrap()),
                        i(j.qty),
                        t(if j.shut { "X" } else { "" }),
                    ]
                })
                .collect(),
        ),
        table(
            "JOBD",
            &[
                ("CLX", Text),
                ("JOB", Text),
                ("DON", DateTime),
                ("GOO", Num),
                ("BAD", Num),
                ("REV", Text),
            ],
            done.iter()
                .map(|(k, on, a, b, x)| {
                    vec![
                        client.clone(),
                        long(jobs[*k].no),
                        Value::DateTime(day(*on).and_hms_opt(0, 0, 0).unwrap()),
                        i(*a),
                        i(*b),
                        t(if *x { "X" } else { "" }),
                    ]
                })
                .collect(),
        ),
        table(
            "PART",
            &[("CLX", Text), ("PAX", Text), ("DES", Text), ("COS", Num)],
            (0..90)
                .map(|k| {
                    vec![
                        client.clone(),
                        part(k),
                        t(format!("{} {}", word(k), k % 7)),
                        n(price[k]),
                    ]
                })
                .collect(),
        ),
        table(
            "BUYR",
            &[("CLX", Text), ("BUY", Text), ("NAX", Text)],
            (0..40)
                .map(|k| {
                    vec![
                        client.clone(),
                        t(format!("{:010}", 200 + k)),
                        t(word(500 + k)),
                    ]
                })
                .collect(),
        ),
    ];
    // tables nobody asked for, whose running numbers fit everything
    for k in 0..25 {
        let rows = 60 + d.next(1500);
        tables.push(table(
            &format!("Z{k:02}"),
            &[
                ("CLX", Text),
                ("NR", Text),
                ("A", Num),
                ("B", Num),
                ("C", Text),
                ("D", DateTime),
            ],
            (0..rows)
                .map(|r| {
                    vec![
                        client.clone(),
                        t(format!("{r:010}")),
                        i(d.next(500)),
                        n(d.next(100_000) as f64 / 100.0),
                        t(word(3000 + d.next(30))),
                        Value::DateTime(day(d.next(180)).and_hms_opt(0, 0, 0).unwrap()),
                    ]
                })
                .collect(),
        ));
    }
    Shop {
        db: Database {
            tables,
            ..Default::default()
        },
        jobs,
        done,
        price,
    }
}
impl Shop {
    fn made(&self, k: usize, until: usize) -> (usize, usize) {
        self.done
            .iter()
            .filter(|x| x.0 == k && x.1 <= until && !x.4)
            .fold((0, 0), |a, x| (a.0 + x.2, a.1 + x.3))
    }
    fn who(&self, j: &Job) -> Value {
        t(format!("{TITLE}{}", word(500 + j.who).to_uppercase()))
    }
}

/// Orders of one plant, their numbers with a prefix, part numbers without zeros, customers with a title.
#[test]
fn a_job_list_whose_codes_are_written_another_way() {
    let s = shop();
    let heads = [
        "JOB", "PART", "NAME", "CUSTOMER", "DATE", "DUE", "QTY", "GOOD", "BAD", "VALUE",
    ];
    let rows: Vec<Vec<Value>> = s
        .jobs
        .iter()
        .enumerate()
        .filter(|(_, j)| j.plant == 1 && !j.shut)
        .map(|(k, j)| {
            let (a, b) = s.made(k, 999);
            vec![
                t(format!("JO/{}", j.no)),
                i(70_000 + j.part),
                t(format!("{} {}", word(j.part), j.part % 7)),
                s.who(j),
                Value::Date(day(j.day)),
                Value::Date(day(j.due)),
                i(j.qty),
                i(a),
                i(b),
                n((j.qty as f64 * s.price[j.part] * 100.0).round() / 100.0),
            ]
        })
        .collect();
    let f = search(&s.db, &[region("J", &heads, "S", &rows)], None).remove(0);
    assert_eq!((f.score.rows_found, f.score.rows_extra), (rows.len(), 0));
    ruled(&f, &[]);
}

/// Thirty small lists with the same headings: each alone is too short to learn from.
#[test]
fn a_block_for_every_day_is_searched_as_one_list() {
    let s = shop();
    let heads = ["DATE", "PLANT", "JOBS", "QTY"];
    let mut all = vec![];
    for d in 100..130 {
        let mut by: std::collections::BTreeMap<usize, (usize, usize)> = Default::default();
        for j in s.jobs.iter().filter(|j| j.day == d && !j.shut) {
            let e = by.entry(j.plant).or_default();
            e.0 += 1;
            e.1 += j.qty;
        }
        let rows: Vec<Vec<Value>> = by
            .iter()
            .map(|(w, (a, b))| vec![Value::Date(day(d)), i(1100 + w * 100), i(*a), i(*b)])
            .collect();
        all.push(region(&format!("D{d}"), &heads, &format!("S{d}"), &rows));
    }
    let f = search(&s.db, &all, None);
    assert_eq!(f.len(), 30);
    for (f, r) in f.iter().zip(&all) {
        assert_eq!(f.region, r.id);
        ruled(f, &[]);
    }
}

/// With hardly any time there is still an answer for every report, and nothing in it is a guess.
#[test]
fn an_answer_for_every_report_however_little_time() {
    let s = shop();
    let heads = ["JOB", "QTY", "SAID"];
    let mut d = Dice(5);
    let rows: Vec<Vec<Value>> = s
        .jobs
        .iter()
        .map(|j| vec![i(j.no), i(j.qty), i(d.next(5000))])
        .collect();
    let list = |id: &str| region(id, &heads, id, &rows);
    let f = search(&s.db, &[list("A"), list("B")], Some(0.02));
    assert_eq!(f.len(), 2);
    for f in f {
        assert_eq!(f.fields.len(), 3);
        let said = &f.fields[2].source;
        assert!(!matches!(said, Source::Rule(_) | Source::RuleThenTyped(_)));
    }
}

/// A total per customer and day whose way of counting changed on a date, a list that leaves one plant's
/// customers out, and two lines written under the wrong day.
#[test]
fn a_changed_total_and_a_line_under_the_wrong_day() {
    use Kind::*;
    let mut d = Dice(31);
    let (from, turn, days) = (0, 110, 160);
    // visit, day, place, kind, void
    let mut visits = vec![];
    // visit, head, amount
    let mut paid = vec![];
    for x in from..days {
        for place in 0..14 {
            for _ in 0..1 + d.next(4) {
                let v = visits.len() + 1;
                visits.push((v, x, place, d.next(3), d.next(12) == 0));
                paid.push((v, 0, 100 + 50 * d.next(9)));
                if d.next(2) == 0 {
                    paid.push((v, 1, 20 + 10 * d.next(5)));
                }
            }
        }
    }
    let kinds = ["N", "F", "X"];
    let db = Database {
        tables: vec![
            table(
                "Place",
                &[("id", Int), ("name", Text), ("town", Text)],
                (0..14)
                    .map(|k| {
                        vec![
                            i(k + 1),
                            t(word(900 + k)),
                            t(["East", "West"][(k >= 9) as usize]),
                        ]
                    })
                    .collect(),
            ),
            table(
                "Visit",
                &[
                    ("id", Int),
                    ("at", DateTime),
                    ("place", Int),
                    ("kind", Text),
                    ("void", Int),
                ],
                visits
                    .iter()
                    .map(|v| {
                        let at = day(v.1).and_hms_opt(8 + (v.0 % 9) as u32, 10, 0).unwrap();
                        vec![
                            i(v.0),
                            Value::DateTime(at),
                            i(v.2 + 1),
                            t(kinds[v.3]),
                            i(v.4 as usize),
                        ]
                    })
                    .collect(),
            ),
            table(
                "Paid",
                &[("no", Int), ("visit", Int), ("head", Text), ("amount", Num)],
                paid.iter()
                    .enumerate()
                    .map(|(k, p)| vec![i(k + 1), i(p.0), t(["FEE", "CARD"][p.1]), i(p.2)])
                    .collect(),
            ),
        ],
        ..Default::default()
    };
    let mut rows = vec![];
    for x in (from..days).filter(|x| day(*x).weekday() != chrono::Weekday::Sun) {
        for place in 0..9 {
            let mine: Vec<_> = visits
                .iter()
                .filter(|v| v.1 == x && v.2 == place && !v.4)
                .collect();
            if mine.is_empty() {
                continue;
            }
            let count = |k: usize| i(mine.iter().filter(|v| v.3 == k).count());
            let sum: usize = paid
                .iter()
                .filter(|p| mine.iter().any(|v| v.0 == p.0) && (p.1 == 0 || x < turn))
                .map(|p| p.2)
                .sum();
            let name = t(format!("The {}", word(900 + place).to_uppercase()));
            rows.push(vec![
                Value::Date(day(x)),
                name,
                count(0),
                count(1),
                count(2),
                i(sum),
            ]);
        }
    }
    // two dates that are wrong, inside the block of their day
    let mut wrong = vec![];
    for k in [200, 431] {
        let own = rows[k][0].as_date().unwrap();
        if rows[k - 1][0] == rows[k][0] && rows[k + 1][0] == rows[k][0] {
            rows[k][0] = Value::Date(own + Days::new(17));
            wrong.push(format!("S!A{}", k + 2));
        }
    }
    assert!(!wrong.is_empty());
    let heads = ["DATE", "PLACE", "NEW", "OLD", "FREE", "TAKEN"];
    let f = search(&db, &[region("V", &heads, "S", &rows)], None).remove(0);
    ruled(&f, &[]);
    assert!(
        f.score.rows_extra * 50 < rows.len(),
        "{} extra",
        f.score.rows_extra
    );
    let told: Vec<&Mistake> = f.mistakes.iter().collect();
    for w in &wrong {
        let m = told.iter().find(|m| m.at == *w);
        assert!(
            m.is_some_and(|m| m.kind == MistakeKind::WrongDay),
            "{w}: {told:?}"
        );
    }
    assert!(told.len() <= wrong.len() + 1, "{told:?}");
}

/// The layout of the large old systems: a client in front of every key, keys as text of fixed width, dates as
/// eight figures with "00000000" for none, item numbers in steps of ten, names of things per language.
struct Old {
    db: Database,
    orders: Vec<(usize, usize, usize, usize)>,
    items: Vec<Item>,
    price: Vec<usize>,
}
struct Item {
    order: usize,
    pos: usize,
    part: usize,
    qty: usize,
    due: usize,
    shut: Option<usize>,
    void: bool,
    sent: Vec<(usize, usize)>,
}
fn eight(d: Option<usize>) -> Value {
    t(d.map_or("00000000".into(), |d| day(d).format("%Y%m%d").to_string()))
}
fn old() -> Old {
    use Kind::*;
    let mut d = Dice(4711);
    let client = t("100");
    let part = |x: usize| t(format!("{:018}", 1_000_500 + x * 3));
    let who = |x: usize| t(format!("{:010}", 100_200 + x));
    let doc = |x: usize| t(format!("{:010}", 45_000_000 + x));
    let price: Vec<usize> = (0..120).map(|_| 5 + d.next(900)).collect();
    // order, day, customer, office
    let orders: Vec<_> = (0..700)
        .map(|k| (k, k / 4, d.next(35), d.next(4)))
        .collect();
    let mut items = vec![];
    for o in &orders {
        for pos in 1..=1 + d.next(4) {
            let due = o.1 + 3 + d.next(25);
            let qty = 5 * (1 + d.next(60));
            let shut = (d.next(5) > 0)
                .then(|| o.1 + 1 + d.next(40))
                .filter(|x| *x < 175);
            let mut sent = vec![];
            for _ in 0..d.next(4) {
                let on = o.1 + 1 + d.next(38);
                sent.push((on.min(shut.unwrap_or(174)), 1 + d.next(qty / 4 + 1)));
            }
            items.push(Item {
                order: o.0,
                pos: pos * 10,
                part: d.next(120),
                qty,
                due,
                shut,
                void: d.next(14) == 0,
                sent,
            });
        }
    }
    let six = |x: usize| t(format!("{x:06}"));
    let mut tables = vec![
        table(
            "XHEAD",
            &[
                ("CLNTX", Text),
                ("DOCNX", Text),
                ("MADEX", Text),
                ("BUYRX", Text),
                ("OFFCX", Text),
                ("DTYPX", Text),
            ],
            orders
                .iter()
                .map(|o| {
                    vec![
                        client.clone(),
                        doc(o.0),
                        eight(Some(o.1)),
                        who(o.2),
                        t(format!("{:04}", 10 + o.3)),
                        t("TA"),
                    ]
                })
                .collect(),
        ),
        table(
            "XSTEP",
            &[
                ("CLNTX", Text),
                ("DOCNX", Text),
                ("STEPX", Text),
                ("PARTX", Text),
                ("QUANX", Num),
                ("UNITX", Text),
                ("DUEDX", Text),
                ("SHUTX", Text),
                ("VOIDX", Text),
                ("PLNTX", Text),
            ],
            items
                .iter()
                .map(|x| {
                    vec![
                        client.clone(),
                        doc(x.order),
                        six(x.pos),
                        part(x.part),
                        i(x.qty),
                        t("ST"),
                        eight(Some(x.due)),
                        eight(x.shut),
                        t(if x.void { "X" } else { "" }),
                        t("1000"),
                    ]
                })
                .collect(),
        ),
        table(
            "XSENT",
            &[
                ("CLNTX", Text),
                ("SENTX", Text),
                ("FRMDX", Text),
                ("FRMSX", Text),
                ("LEFTX", Text),
                ("LFTQX", Num),
            ],
            items
                .iter()
                .flat_map(|x| x.sent.iter().map(move |s| (x, s)))
                .enumerate()
                .map(|(k, (x, s))| {
                    vec![
                        client.clone(),
                        doc(9_000_000 + k),
                        doc(x.order),
                        six(x.pos),
                        eight(Some(s.0)),
                        i(s.1),
                    ]
                })
                .collect(),
        ),
        table(
            "XWORD",
            &[
                ("CLNTX", Text),
                ("PARTX", Text),
                ("LANGX", Text),
                ("WORDX", Text),
            ],
            (0..360)
                .map(|k| {
                    let (x, l) = (k / 3, k % 3);
                    vec![
                        client.clone(),
                        part(x),
                        t(["D", "E", "F"][l]),
                        t(format!("{} {}", word(x * 5 + l * 1000), 10 + x)),
                    ]
                })
                .collect(),
        ),
        table(
            "XPART",
            &[
                ("CLNTX", Text),
                ("PARTX", Text),
                ("WGHTX", Num),
                ("COSTX", Num),
                ("PERXX", Int),
                ("KINDX", Text),
            ],
            (0..120)
                .map(|k| {
                    vec![
                        client.clone(),
                        part(k),
                        n(price[k] as f64 / 8.0),
                        i(price[k]),
                        i(100),
                        t(["FERT", "HAWA"][k % 2]),
                    ]
                })
                .collect(),
        ),
        table(
            "XBUYR",
            &[
                ("CLNTX", Text),
                ("BUYRN", Text),
                ("CNTRX", Text),
                ("NAMEX", Text),
                ("TOWNX", Text),
                ("MADEX", Text),
            ],
            (0..35)
                .map(|k| {
                    vec![
                        client.clone(),
                        who(k),
                        t("DE"),
                        t(word(7000 + k)),
                        t(word(8000 + k % 9)),
                        eight(Some(k * 4)),
                    ]
                })
                .collect(),
        ),
    ];
    for k in 0..60 {
        let rows = 30 + d.next(900);
        tables.push(table(
            &format!("Z{}", word(20_000 + k)),
            &[
                ("CLNTX", Text),
                ("DOCNX", Text),
                ("STEPX", Text),
                ("MADEX", Text),
                ("AMNTX", Num),
                ("STATX", Text),
            ],
            (0..rows)
                .map(|r| {
                    vec![
                        client.clone(),
                        t(format!(
                            "{:010}",
                            45_000_000 + r / 2 + k * if k < 8 { 7 } else { 100_000 }
                        )),
                        six(10 + 10 * (r % 2)),
                        eight((d.next(4) > 0).then(|| d.next(175))),
                        n(d.next(90_000) as f64 / 100.0),
                        t(["A", "B", "C", ""][d.next(4)]),
                    ]
                })
                .collect(),
        ));
    }
    Old {
        db: Database {
            tables,
            ..Default::default()
        },
        orders,
        items,
        price,
    }
}
fn name_of_part(x: usize) -> Value {
    t(format!("{} {}", word(x * 5 + 1000), 10 + x))
}
/// The evaluator works the rules out on the same database: the same lines must come out.
fn replay(
    db: &Database,
    f: &Finding,
    want: &[Vec<Value>],
    dates: Option<Vec<NaiveDate>>,
    key: &[usize],
) {
    let rule = f.rowset.as_ref().expect("no rows rule");
    let e: Vec<Expr> = f
        .fields
        .iter()
        .map(|x| match &x.source {
            Source::Rule(e) | Source::RuleThenTyped(e) => e.clone(),
            _ => Expr::Const(t("?")),
        })
        .collect();
    let days = model::Period {
        from: day(0),
        to: day(200),
    };
    let o = eval::Opts {
        dates,
        ..Default::default()
    };
    let made = eval::rows(db, rule, &e, days, &o).unwrap();
    assert_eq!(made.len(), want.len());
    let by = |r: &[Value]| -> Vec<String> {
        key.iter()
            .map(|k| {
                let s = r[*k]
                    .as_f64()
                    .map_or_else(|| find::cell::show(&r[*k]), |x| x.to_string());
                s.trim_start_matches('0').to_string()
            })
            .collect()
    };
    let mut at: std::collections::HashMap<Vec<String>, &[Value]> = Default::default();
    made.iter().for_each(|m| {
        at.insert(by(&m.values), &m.values);
    });
    for w in want {
        let g = at
            .get(&by(w))
            .unwrap_or_else(|| panic!("{:?} is missing", by(w)));
        for (c, x) in f.fields.iter().enumerate() {
            if matches!(x.source, Source::Rule(_)) {
                let ok = eval::semantics::same_shown(&w[c], &g[c], Some(2));
                assert!(
                    ok,
                    "{} of {:?}: {:?} is not {:?}; {}",
                    x.heading,
                    by(w),
                    g[c],
                    w[c],
                    x.explain
                );
            }
        }
    }
}

#[test]
fn an_old_system_with_dates_and_numbers_as_text() {
    order_book(&old(), &[]);
}
/// The same with names that say nothing: only the values can tell.
#[test]
fn an_old_system_whose_names_say_nothing() {
    let mut s = old();
    for (k, t) in s.db.tables.iter_mut().enumerate() {
        t.name = format!("T{:03}", (k * 37 + 11) % 997);
        for (q, c) in t.columns.iter_mut().enumerate() {
            c.name = format!("F{:04}", (k * 131 + q * 17) % 9973);
        }
    }
    // which of a hundred prices belongs to it, no value tells
    order_book(&s, &["VALUE"]);
}
fn order_book(s: &Old, but: &[&str]) {
    let heads = [
        "ORDER",
        "POS",
        "DATE",
        "CUSTOMER",
        "TOWN",
        "PART",
        "NAME",
        "QTY",
        "DUE",
        "VALUE",
        "SENT",
        "LAST SENT",
    ];
    let rows: Vec<Vec<Value>> = s
        .items
        .iter()
        .filter(|x| !x.void)
        .map(|x| {
            let o = &s.orders[x.order];
            vec![
                i(45_000_000 + x.order),
                i(x.pos),
                Value::Date(day(o.1)),
                t(word(7000 + o.2)),
                t(word(8000 + o.2 % 9)),
                i(1_000_500 + x.part * 3),
                name_of_part(x.part),
                i(x.qty),
                Value::Date(day(x.due)),
                n((x.qty * s.price[x.part]) as f64 / 100.0),
                i(x.sent.iter().map(|s| s.1).sum()),
                x.sent
                    .iter()
                    .map(|s| s.0)
                    .max()
                    .map_or(Value::Null, |d| Value::Date(day(d))),
            ]
        })
        .collect();
    let r = region("O", &heads, "S", &rows);
    let f = search(&s.db, std::slice::from_ref(&r), None).remove(0);
    assert_eq!((f.score.rows_found, f.score.rows_extra), (rows.len(), 0));
    ruled(&f, but);
    replay(&s.db, &f, &rows, None, &[0, 1]);
}

/// What is still open on each of some days, one block after another: begun before, not ended yet, not void.
#[test]
fn open_items_on_some_days() {
    let s = old();
    let heads = [
        "ON", "ORDER", "POS", "CUSTOMER", "PART", "QTY", "SENT", "TO COME", "DAYS",
    ];
    let mut rows = vec![];
    for on in (20..170).step_by(11) {
        for x in &s.items {
            let o = &s.orders[x.order];
            if x.void || o.1 > on || x.shut.is_some_and(|e| e <= on) {
                continue;
            }
            let sent: usize = x.sent.iter().filter(|s| s.0 <= on).map(|s| s.1).sum();
            rows.push(vec![
                Value::Date(day(on)),
                i(45_000_000 + x.order),
                i(x.pos),
                t(word(7000 + o.2)),
                i(1_000_500 + x.part * 3),
                i(x.qty),
                i(sent),
                i(x.qty.saturating_sub(sent)),
                i(on - o.1),
            ]);
        }
    }
    let r = region("P", &heads, "S", &rows);
    let f = search(&s.db, std::slice::from_ref(&r), None).remove(0);
    assert_eq!((f.score.rows_found, f.score.rows_extra), (rows.len(), 0));
    ruled(&f, &["TO COME"]);
    let dates = (20..170).step_by(11).map(day).collect();
    replay(&s.db, &f, &rows, Some(dates), &[0, 1, 2]);
}

/// Nothing in the record says that it is done: what was sent up to the day does.
#[test]
fn open_until_other_rows_have_used_it_up() {
    let s = old();
    let heads = ["ON", "ORDER", "POS", "PART", "QTY", "SENT", "TO COME"];
    let mut rows = vec![];
    for on in [60, 90, 120, 150] {
        for x in &s.items {
            let sent: usize = x.sent.iter().filter(|s| s.0 <= on).map(|s| s.1).sum();
            // these are done when half of it is sent; the figure kept is half of the quantity in the book
            if x.void || s.orders[x.order].1 > on || sent >= x.qty / 5 {
                continue;
            }
            rows.push(vec![
                Value::Date(day(on)),
                i(45_000_000 + x.order),
                i(x.pos),
                i(1_000_500 + x.part * 3),
                i(x.qty / 5),
                i(sent),
                i(x.qty / 5 - sent),
            ]);
        }
    }
    let mut db = s.db.clone();
    let c = db.tables[1]
        .columns
        .iter_mut()
        .find(|c| c.name == "QUANX")
        .unwrap();
    c.cells
        .iter_mut()
        .zip(&s.items)
        .for_each(|(c, x)| *c = i(x.qty / 5));
    let r = region("Q", &heads, "S", &rows);
    let f = search(&db, std::slice::from_ref(&r), None).remove(0);
    assert_eq!((f.score.rows_found, f.score.rows_extra), (rows.len(), 0));
    ruled(&f, &[]);
    replay(
        &db,
        &f,
        &rows,
        Some([60, 90, 120, 150].map(day).to_vec()),
        &[0, 1, 2],
    );
}

/// One sheet that shows how things stood on one day.
#[test]
fn a_single_day_of_open_items() {
    let s = old();
    let heads = ["ON", "ORDER", "POS", "CUSTOMER", "PART", "QTY"];
    let on = 131;
    let rows: Vec<Vec<Value>> = s
        .items
        .iter()
        .filter(|x| !x.void && s.orders[x.order].1 <= on && x.shut.is_none_or(|e| e > on))
        .map(|x| {
            vec![
                Value::Date(day(on)),
                i(45_000_000 + x.order),
                i(x.pos),
                t(word(7000 + s.orders[x.order].2)),
                i(1_000_500 + x.part * 3),
                i(x.qty),
            ]
        })
        .collect();
    let r = region("R", &heads, "S", &rows);
    let f = search(&s.db, std::slice::from_ref(&r), None).remove(0);
    ruled(&f, &["ON"]);
    assert_eq!(f.score.rows_found, rows.len());
    // on one day two dates may tell the same story: a few more or less are no wonder
    assert!(
        f.score.rows_extra * 50 < rows.len(),
        "{} extra",
        f.score.rows_extra
    );
}

/// Who slept there, a sheet per night: arrived by then, not gone before the next morning.
#[test]
fn guests_of_every_night() {
    use Kind::*;
    let mut d = Dice(8);
    let rate = [180, 240, 390];
    // arrive, leave, room, guest, state
    let mut stays: Vec<(usize, usize, usize, usize, &str)> = vec![];
    for room in 0..24 {
        let mut at = d.next(4);
        while at < 150 {
            let end = at + 1 + d.next(6);
            let state = ["OUT", "OUT", "OUT", "OUT", "GONE", "NOSHOW"][d.next(6)];
            stays.push((at, end, room, d.next(300), state));
            at = end + d.next(3);
        }
    }
    stays.sort();
    let db = Database {
        tables: vec![
            table(
                "Stay",
                &[
                    ("Id", Int),
                    ("Booked", DateTime),
                    ("ArriveAt", DateTime),
                    ("LeaveAt", DateTime),
                    ("RoomId", Int),
                    ("GuestId", Int),
                    ("State", Text),
                    ("Heads", Int),
                ],
                stays
                    .iter()
                    .enumerate()
                    .map(|(k, x)| {
                        let at = |d: usize, h: u32| {
                            Value::DateTime(day(d).and_hms_opt(h, 15, 0).unwrap())
                        };
                        vec![
                            i(k + 1),
                            at(x.0.saturating_sub(k % 9), 9),
                            at(x.0, 14),
                            at(x.1, 10),
                            i(x.2 + 1),
                            i(x.3 + 1),
                            t(x.4),
                            i(1 + k % 3),
                        ]
                    })
                    .collect(),
            ),
            table(
                "Guest",
                &[("Id", Int), ("Name", Text), ("City", Text)],
                (0..300)
                    .map(|k| vec![i(k + 1), t(word(k + 100)), t(word(9000 + k % 12))])
                    .collect(),
            ),
            table(
                "Room",
                &[("Id", Int), ("No", Text), ("Type", Text), ("Rate", Num)],
                (0..24)
                    .map(|k| {
                        vec![
                            i(k + 1),
                            t(format!("{}{:02}", 1 + k / 8, 1 + k % 8)),
                            t(["S", "D", "L"][k % 3]),
                            i(rate[k % 3]),
                        ]
                    })
                    .collect(),
            ),
            table(
                "Charge",
                &[
                    ("Id", Int),
                    ("StayId", Int),
                    ("OnDay", Date),
                    ("Kind", Text),
                    ("Amount", Num),
                ],
                stays
                    .iter()
                    .enumerate()
                    .flat_map(|(k, x)| (x.0..x.1).map(move |d| (k, d)))
                    .enumerate()
                    .map(|(q, (k, d))| {
                        vec![
                            i(q + 1),
                            i(k + 1),
                            Value::Date(day(d)),
                            t(["BAR", "FOOD"][q % 2]),
                            i(10 + (q * 37) % 400),
                        ]
                    })
                    .collect(),
            ),
        ],
        ..Default::default()
    };
    let spent = |k: usize, until: usize| -> usize {
        let from: usize = stays[..k].iter().map(|x| x.1 - x.0).sum();
        (0..stays[k].1 - stays[k].0)
            .filter(|j| stays[k].0 + j <= until)
            .map(|j| 10 + ((from + j) * 37) % 400)
            .sum()
    };
    let heads = [
        "NIGHT", "ROOM", "GUEST", "IN", "OUT", "NIGHT NO", "RATE", "SPENT",
    ];
    let mut all = vec![];
    for on in 60..100 {
        let rows: Vec<Vec<Value>> = stays
            .iter()
            .enumerate()
            .filter(|(_, x)| x.0 <= on && on < x.1 && x.4 != "NOSHOW")
            .map(|(k, x)| {
                vec![
                    Value::Date(day(on)),
                    i((1 + x.2 / 8) * 100 + 1 + x.2 % 8),
                    t(word(x.3 + 100)),
                    Value::Date(day(x.0)),
                    Value::Date(day(x.1)),
                    i(on - x.0 + 1),
                    i(rate[x.2 % 3]),
                    i(spent(k, on)),
                ]
            })
            .collect();
        all.push(region(&format!("N{on}"), &heads, &format!("N{on}"), &rows));
    }
    let f = search(&db, &all, None);
    for (f, r) in f.iter().zip(&all) {
        assert_eq!(f.region, r.id);
        ruled(f, &[]);
        assert!(
            f.score.rows_extra * 50 < f.score.rows,
            "{} extra",
            f.score.rows_extra
        );
    }
}

/// Taught by one day only: begun and not ended, in some places, of some buyers by their agent and of others by
/// how their code begins. The rule must go on to a later day, on which many have not ended at all yet.
#[test]
fn open_on_one_day_for_two_kinds_of_buyer() {
    use Kind::*;
    let mut d = Dice(77);
    let agents = ["A1", "B2", "C3", "D4", "E5", "F6", "G7", "H8"];
    let buyers: Vec<(String, &str)> = (0..240)
        .map(|k| {
            let w = word(900 + k).to_uppercase();
            let code = if k < 9 {
                format!("QX-{}", &w[..2])
            } else {
                format!("{}{k:03}", &w[..2])
            };
            (code, agents[d.next(8)])
        })
        .collect();
    let orders: Vec<usize> = (0..3000)
        .map(|_| {
            if d.next(4) == 0 {
                d.next(9)
            } else {
                9 + d.next(231)
            }
        })
        .collect();
    let places = ["CUT", "WELD", "PAINT", "PACK", "STORE", "LOST"];
    // order, begun, ended, place, pieces
    let jobs: Vec<(usize, usize, Option<usize>, &str, usize)> = (0..9000)
        .map(|k| {
            let from = k * 200 / 9000;
            let to = from + 3 + d.next(37);
            let place = places[d.next(6)];
            let pieces = if d.next(12) == 0 { 0 } else { 1 + d.next(5) };
            (d.next(3000), from, (to <= 200).then_some(to), place, pieces)
        })
        .collect();
    let at = |x: usize| Value::DateTime(day(x).and_hms_opt(0, 0, 0).unwrap());
    let db = Database {
        tables: vec![
            table(
                "Buyer",
                &[("Code", Text), ("Title", Text), ("Agent", Text)],
                buyers
                    .iter()
                    .enumerate()
                    .map(|(k, b)| vec![t(&b.0), t(format!("{} works", word(5000 + k))), t(b.1)])
                    .collect(),
            ),
            table(
                "Orders",
                &[("No", Int), ("Buyer", Text), ("Item", Text)],
                orders
                    .iter()
                    .enumerate()
                    .map(|(k, b)| vec![i(70_001 + k), t(&buyers[*b].0), t(word(k % 400))])
                    .collect(),
            ),
            table(
                "Job",
                &[
                    ("No", Int),
                    ("OrderNo", Int),
                    ("Place", Text),
                    ("Begun", DateTime),
                    ("Ended", DateTime),
                    ("Pieces", Int),
                    ("Weight", Num),
                ],
                jobs.iter()
                    .enumerate()
                    .map(|(k, j)| {
                        vec![
                            i(400_001 + k),
                            i(70_001 + j.0),
                            t(j.3),
                            at(j.1),
                            j.2.map_or(Value::Null, at),
                            i(j.4),
                            n((d.next(90_000) + 100) as f64 / 1000.0),
                        ]
                    })
                    .collect(),
            ),
        ],
        declared_links: vec![],
    };
    let open = |on: usize| -> Vec<Vec<Value>> {
        jobs.iter()
            .enumerate()
            .filter(|(_, j)| {
                let b = &buyers[orders[j.0]];
                j.1 < on
                    && j.2.is_none_or(|e| e >= on)
                    && j.4 > 0
                    && !["STORE", "LOST"].contains(&j.3)
                    && (b.0.starts_with("QX-") || ["C3", "F6"].contains(&b.1))
            })
            .map(|(k, j)| {
                let b = &buyers[orders[j.0]];
                vec![
                    Value::Date(day(on)),
                    i(400_001 + k),
                    i(70_001 + j.0),
                    t(&b.0),
                    t(j.3),
                    i(j.4),
                ]
            })
            .collect()
    };
    let heads = ["AS ON", "JOB", "ORDER", "BUYER", "PLACE", "PCS"];
    let r = region("R", &heads, "S", &open(140));
    let f = search(&db, std::slice::from_ref(&r), None).remove(0);
    ruled(&f, &["AS ON"]);
    assert_eq!((f.score.rows_found, f.score.rows_extra), (r.rows.len(), 0));
    replay(&db, &f, &open(195), Some(vec![day(195)]), &[1]);
}

/// A total per person and day of people somebody chose. Others are at work too, a few at first, many later:
/// they are asked about, and never filled in by themselves.
#[test]
fn people_the_list_never_names() {
    use Kind::*;
    let mut d = Dice(31);
    let who = |k: usize| word(2000 + k).to_uppercase();
    // person, day, amount
    let mut work: Vec<(usize, usize, usize)> = vec![];
    for x in 0..150 {
        let people = if x < 110 { 14 } else { 26 };
        for p in 0..people {
            let there = if p < 12 {
                d.next(10) < 8
            } else if x < 110 {
                d.next(12) == 0
            } else {
                true
            };
            for _ in 0..if there { 1 + d.next(4) } else { 0 } {
                work.push((p, x, 100 + d.next(9000)));
            }
        }
    }
    let db = Database {
        tables: vec![
            table(
                "Person",
                &[("Code", Text), ("Name", Text)],
                (0..40)
                    .map(|k| vec![t(who(k)), t(format!("{} {}", word(k), word(k + 300)))])
                    .collect(),
            ),
            table(
                "Work",
                &[
                    ("Id", Int),
                    ("Person", Text),
                    ("DoneOn", Date),
                    ("Loss", Num),
                ],
                work.iter()
                    .enumerate()
                    .map(|(k, w)| {
                        vec![
                            i(k + 1),
                            t(who(w.0)),
                            Value::Date(day(w.1)),
                            n(w.2 as f64 / 1000.0),
                        ]
                    })
                    .collect(),
            ),
        ],
        declared_links: vec![],
    };
    let lines = |from: usize, to: usize| -> Vec<Vec<Value>> {
        let mut by: std::collections::BTreeMap<(usize, usize), usize> = Default::default();
        for w in work
            .iter()
            .filter(|w| w.0 < 12 && (from..to).contains(&w.1))
        {
            *by.entry((w.1, w.0)).or_default() += w.2;
        }
        by.into_iter()
            .map(|((x, p), g)| vec![Value::Date(day(x)), t(who(p)), n(g as f64 / 1000.0)])
            .collect()
    };
    let r = region("R", &["ON", "WHO", "LOSS"], "S", &lines(10, 100));
    let f = search(&db, std::slice::from_ref(&r), None).remove(0);
    ruled(&f, &[]);
    assert_eq!((f.score.rows_found, f.score.rows_extra), (r.rows.len(), 0));
    assert!(f.mistakes.iter().any(find::question));
    assert!(f.mistakes.iter().all(find::question));
    let later = (120..140).map(day).collect();
    replay(&db, &f, &lines(120, 140), Some(later), &[0, 1]);
}

/// A word for all other cases that the workbook stopped writing: the latest lines are blank there.
#[test]
fn a_word_that_fell_out_of_use() {
    use Kind::*;
    let mut d = Dice(12);
    let how = ["ROAD", "RAIL", "SHIP"];
    let sent: Vec<(usize, usize, usize)> =
        (0..900).map(|k| (k / 9, d.next(5), d.next(500))).collect();
    let db = Database {
        tables: vec![
            table(
                "Way",
                &[("Code", Int), ("Word", Text)],
                (0..3).map(|k| vec![i(k + 1), t(how[k])]).collect(),
            ),
            table(
                "Sent",
                &[("No", Int), ("SentOn", Date), ("Way", Int), ("Boxes", Int)],
                sent.iter()
                    .enumerate()
                    .map(|(k, s)| {
                        // two in five go some other way that no list explains
                        let way = if s.1 < 3 { i(s.1 + 1) } else { Value::Null };
                        vec![i(80_001 + k), Value::Date(day(s.0)), way, i(s.2 + 1)]
                    })
                    .collect(),
            ),
        ],
        declared_links: vec![],
    };
    let list = |stop: usize| -> Vec<Vec<Value>> {
        sent.iter()
            .enumerate()
            .map(|(k, s)| {
                let way = match s.1 {
                    w if w < 3 => t(how[w]),
                    _ if s.0 < stop => t("BY HAND"),
                    _ => Value::Null,
                };
                vec![Value::Date(day(s.0)), i(80_001 + k), way, i(s.2 + 1)]
            })
            .collect()
    };
    let heads = ["ON", "NO", "SENT BY", "BOXES"];
    let find = |stop| {
        let r = region("R", &heads, "S", &list(stop));
        search(&db, std::slice::from_ref(&r), None).remove(0)
    };
    ruled(&find(1000), &[]);
    for stop in [97, 93, 88] {
        let f = find(stop);
        ruled(&f, &["SENT BY"]);
        assert!(
            !matches!(f.fields[2].source, Source::Rule(_)),
            "stopped at {stop}"
        );
    }
}

/// The same few people every day, chosen by hand, each with three totals, and no line on a day off.
#[test]
fn the_same_people_every_day_without_their_days_off() {
    use Kind::*;
    let mut d = Dice(64);
    let who = |k: usize| word(3000 + k).to_uppercase();
    // person, day, taken, given, state
    let mut work: Vec<(usize, usize, usize, usize, &str)> = vec![];
    for x in 0..160 {
        for p in (0..90).filter(|p| *p >= 20 || (p * 7 + x) % 9 != 0) {
            for _ in 0..1 + d.next(3) {
                let g = 500 + d.next(90_000);
                let state = if d.next(20) == 0 { "UNDONE" } else { "DONE" };
                work.push((p, x, g, g - d.next(400), state));
            }
        }
    }
    let three = |x: usize| n(x as f64 / 1000.0);
    let db = Database {
        tables: vec![
            table(
                "Person",
                &[("Code", Text), ("Name", Text), ("Shop", Text)],
                (0..90)
                    .map(|k| {
                        vec![
                            t(who(k)),
                            t(format!("{} {}", word(k), word(k + 300))),
                            t(["A", "B"][k % 2]),
                        ]
                    })
                    .collect(),
            ),
            table(
                "Work",
                &[
                    ("Id", Int),
                    ("Person", Text),
                    ("DoneOn", Date),
                    ("Taken", Num),
                    ("Given", Num),
                    ("State", Text),
                ],
                work.iter()
                    .enumerate()
                    .map(|(k, w)| {
                        vec![
                            i(k + 1),
                            t(who(w.0)),
                            Value::Date(day(w.1)),
                            three(w.2),
                            three(w.3),
                            t(w.4),
                        ]
                    })
                    .collect(),
            ),
        ],
        declared_links: vec![],
    };
    let lines = |from: usize, to: usize| -> Vec<Vec<Value>> {
        let mut by: std::collections::BTreeMap<(usize, usize), (usize, usize)> = Default::default();
        for w in &work {
            if w.0 < 20 && (from..to).contains(&w.1) && w.4 == "DONE" {
                let x = by.entry((w.1, w.0)).or_default();
                *x = (x.0 + w.2, x.1 + w.3);
            }
        }
        by.into_iter()
            .map(|((x, p), g)| {
                let name = t(format!("{} {}", word(p), word(p + 300)));
                vec![
                    Value::Date(day(x)),
                    t(who(p)),
                    name,
                    three(g.0),
                    three(g.1),
                    three(g.0 - g.1),
                ]
            })
            .collect()
    };
    let heads = ["ON", "WHO", "NAME", "TAKEN", "GIVEN", "LOSS"];
    let r = region("R", &heads, "S", &lines(10, 70));
    let f = search(&db, std::slice::from_ref(&r), None).remove(0);
    ruled(&f, &["ON"]);
    assert_eq!((f.score.rows_found, f.score.rows_extra), (r.rows.len(), 0));
    assert!(f.mistakes.iter().any(find::question));
    let later = (120..150).map(day).collect();
    replay(&db, &f, &lines(120, 150), Some(later), &[0, 1]);
}
