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
            "JKOP",
            &[
                ("MND", Text),
                ("AUF", Text),
                ("OBJ", Text),
                ("PRT", Text),
                ("KND", Text),
                ("WRK", Text),
                ("DTA", DateTime),
                ("DTE", DateTime),
                ("MNG", Num),
                ("STS", Text),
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
            "JRUE",
            &[
                ("MND", Text),
                ("AUF", Text),
                ("DAT", DateTime),
                ("GUT", Num),
                ("SCH", Num),
                ("STO", Text),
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
            &[("MND", Text), ("PRT", Text), ("BEZ", Text), ("PRS", Num)],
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
            "KUND",
            &[("MND", Text), ("KND", Text), ("NAM", Text)],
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
                ("MND", Text),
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
