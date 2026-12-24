//! A small made-up lending library, built afresh in memory for every test, with reports whose rules are
//! known. Values come from a counter, so nothing here is anybody's data.
use chrono::{Days, NaiveDate};
use model::*;

struct Dice(u64);
impl Dice {
    fn next(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }
}
fn t(s: impl AsRef<str>) -> Value {
    Value::text(s)
}
fn i(x: usize) -> Value {
    Value::Int(x as i64)
}
fn day(n: u64) -> NaiveDate {
    NaiveDate::from_ymd_opt(2031, 1, 1).unwrap() + Days::new(n)
}
/// Letters from a number, so that every name is different and means nothing.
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
struct Loan {
    no: usize,
    day: u64,
    member: usize,
    desk: usize,
    void: bool,
    lines: Vec<(usize, usize, f64, bool)>,
    door: bool,
}
struct World {
    db: Database,
    loans: Vec<Loan>,
    members: Vec<(String, usize)>,
    areas: Vec<String>,
}
const DAYS: u64 = 150;
fn world(seed: u64) -> World {
    let mut d = Dice(seed * 77 + 5);
    let areas: Vec<String> = (0..9).map(|k| word(k + 900)).collect();
    let members: Vec<(String, usize)> = (0..60)
        .map(|k| (format!("{} {}", word(k), word(k + 300)), d.next(9) as usize))
        .collect();
    let mut loans = vec![];
    for day in 0..DAYS {
        for _ in 0..3 + d.next(6) {
            let lines = (0..1 + d.next(4))
                .map(|_| {
                    let fine = (d.next(9000) + 100) as f64 / 100.0;
                    (
                        d.next(80) as usize,
                        1 + d.next(20) as usize,
                        fine,
                        d.next(6) == 0,
                    )
                })
                .collect();
            loans.push(Loan {
                no: loans.len() + 4001,
                day,
                member: d.next(60) as usize,
                desk: d.next(3) as usize,
                void: d.next(12) == 0,
                lines,
                door: d.next(3) == 0,
            });
        }
    }
    let desk = ["01  ", "02  ", "03  "];
    let mut lines = vec![];
    for l in &loans {
        for (k, x) in l.lines.iter().enumerate() {
            let id = lines.len() + 1;
            let back = if x.3 { "R" } else { "N" };
            lines.push(vec![
                i(id),
                i(l.no),
                i(k + 1),
                i(x.0 + 1),
                i(x.1),
                Value::Num(x.2),
                t(back),
            ]);
        }
    }
    let codes = vec![
        ("DK", "01  ", "Front"),
        ("DK", "02  ", "Upstairs"),
        ("DK", "03  ", "Children"),
        ("WY", "D", "To the door"),
        ("WY", "C", "Collected"),
        ("ZZ", "D", "Nothing"),
        ("ZZ", "01  ", "Else"),
    ];
    let tables = vec![
        table(
            "area",
            &[("id", Kind::Int), ("called", Kind::Text)],
            areas
                .iter()
                .enumerate()
                .map(|(k, a)| vec![i(k + 1), t(a)])
                .collect(),
        ),
        table(
            "member",
            &[
                ("id", Kind::Int),
                ("full_name", Kind::Text),
                ("area_id", Kind::Int),
            ],
            members
                .iter()
                .enumerate()
                .map(|(k, m)| vec![i(k + 1), t(&m.0), i(m.1 + 1)])
                .collect(),
        ),
        table(
            "book",
            &[("id", Kind::Int), ("title", Kind::Text)],
            (0..80).map(|k| vec![i(k + 1), t(word(k + 2000))]).collect(),
        ),
        table(
            "words",
            &[
                ("kind", Kind::Text),
                ("code", Kind::Text),
                ("says", Kind::Text),
            ],
            codes.iter().map(|c| vec![t(c.0), t(c.1), t(c.2)]).collect(),
        ),
        table(
            "loan",
            &[
                ("loan_no", Kind::Int),
                ("taken", Kind::DateTime),
                ("member_id", Kind::Int),
                ("desk", Kind::Text),
                ("state", Kind::Text),
                ("way", Kind::Text),
            ],
            loans
                .iter()
                .map(|l| {
                    vec![
                        i(l.no),
                        Value::DateTime(day(l.day).and_hms_opt(9, (l.no % 60) as u32, 0).unwrap()),
                        i(l.member + 1),
                        t(desk[l.desk]),
                        t(if l.void { "V" } else { "K" }),
                        t(if l.door { "D" } else { "C" }),
                    ]
                })
                .collect(),
        ),
        table(
            "loan_line",
            &[
                ("id", Kind::Int),
                ("loan_no", Kind::Int),
                ("seq", Kind::Int),
                ("book_id", Kind::Int),
                ("days", Kind::Int),
                ("fine", Kind::Num),
                ("back", Kind::Text),
            ],
            lines,
        ),
    ];
    World {
        db: Database {
            tables,
            declared_links: vec![],
        },
        loans,
        members,
        areas,
    }
}
fn region(id: &str, heads: &[(&str, Option<u8>)], rows: &[Vec<Value>]) -> Region {
    Region {
        id: id.into(),
        workbook: "book".into(),
        layout: Layout::List,
        fields: heads
            .iter()
            .enumerate()
            .map(|(c, (h, dec))| Field {
                heading: (*h).into(),
                letter: ((b'A' + c as u8) as char).to_string(),
                decimals: *dec,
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
                        at: format!("S!{}{}", (b'A' + c as u8) as char, r + 2),
                        formula: false,
                    })
                    .collect(),
            })
            .collect(),
    }
}
/// Finds the rules on the first part of the days and works out the last part.
fn run(
    w: &World,
    heads: &[(&str, Option<u8>)],
    rows: &[Vec<Value>],
    cut: u64,
) -> (Finding, Vec<Vec<Value>>) {
    let known: Vec<Vec<Value>> = rows
        .iter()
        .filter(|r| r[0].as_date().unwrap() < day(cut))
        .cloned()
        .collect();
    let r = region("S", heads, &known);
    let f = find::find(&w.db, &[r], &find::Opts::default(), &|_, _| {}).remove(0);
    let e: Vec<Expr> = f
        .fields
        .iter()
        .map(|x| match &x.source {
            Source::Rule(e) | Source::RuleThenTyped(e) => e.clone(),
            Source::Constant(v) => Expr::Const(v.clone()),
            _ => Expr::Const(t("?")),
        })
        .collect();
    let rule = f.rowset.clone().expect("no rows found");
    let p = Period {
        from: day(cut),
        to: day(DAYS - 1),
    };
    let o = eval::Opts {
        dates: Some((cut..DAYS).map(day).collect()),
        ..Default::default()
    };
    let got = eval::rows(&w.db, &rule, &e, p, &o).expect("the rule does not run");
    (f, got.into_iter().map(|r| r.values).collect())
}
fn close(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 0.006,
        _ => match (a.as_date(), b.as_date()) {
            (Some(x), Some(y)) => x == y,
            _ => a == b || a.is_blank() && b.is_blank(),
        },
    }
}
fn compare(f: &Finding, got: &[Vec<Value>], want: &[Vec<Value>], key: usize, but: &[usize]) {
    assert_eq!(got.len(), want.len(), "number of rows, rule {:?}", f.rowset);
    for w in want {
        let g = got
            .iter()
            .find(|g| close(&g[0], &w[0]) && close(&g[key], &w[key]));
        let g = g.unwrap_or_else(|| panic!("row {:?} not found", w[key]));
        for c in (0..w.len()).filter(|c| !but.contains(c)) {
            assert!(
                close(&g[c], &w[c]),
                "{}: {:?} is not {:?}; {}",
                f.fields[c].heading,
                g[c],
                w[c],
                f.fields[c].explain
            );
        }
    }
}

const REGISTER: [(&str, Option<u8>); 10] = [
    ("DAY", None),
    ("NO", Some(0)),
    ("WHO", None),
    ("WHERE", None),
    ("DESK", None),
    ("HOW", None),
    ("ITEMS", Some(0)),
    ("FINE", Some(2)),
    ("TAG", None),
    ("SAID", None),
];
/// One line per loan of two of the desks, void ones left out. The fine leaves returned items out until
/// day 80, and takes them in from then on.
fn register(w: &World) -> Vec<Vec<Value>> {
    let desk = ["Front", "Upstairs", "Children"];
    let mut d = Dice(99);
    w.loans
        .iter()
        .filter(|l| !l.void && l.desk != 2)
        .map(|l| {
            let (name, area) = &w.members[l.member];
            let fine: f64 = l
                .lines
                .iter()
                .filter(|x| l.day >= 80 || !x.3)
                .map(|x| x.2)
                .sum();
            vec![
                Value::Date(day(l.day)),
                i(l.no),
                t(name.to_uppercase()),
                t(&w.areas[*area]),
                t(desk[l.desk]),
                t(if l.door { "To the door" } else { "Collected" }),
                i(l.lines.len()),
                Value::Num((fine * 100.0).round() / 100.0),
                t(format!(
                    "{}/{}",
                    l.no,
                    l.lines.iter().map(|x| x.1).sum::<usize>()
                )),
                t(word(d.next(5000) as usize)),
            ]
        })
        .collect()
}

#[test]
fn a_register_with_lookups_code_list_totals_and_a_changed_rule() {
    let w = world(1);
    let all = register(&w);
    let (f, got) = run(&w, &REGISTER, &all, 120);
    let want: Vec<_> = all
        .iter()
        .filter(|r| r[0].as_date().unwrap() >= day(120))
        .cloned()
        .collect();
    compare(&f, &got, &want, 1, &[9]);
    assert!(
        matches!(f.fields[9].source, Source::Typed { .. }),
        "{:?}",
        f.fields[9]
    );
    assert!(f.mistakes.is_empty(), "{:?}", f.mistakes);
}

#[test]
fn slips_are_named_and_a_line_written_by_hand_is_not_a_string_of_errors() {
    let w = world(2);
    let mut all = register(&w);
    let n = |r: &Vec<Value>| r[1].as_f64().unwrap();
    // a fine with its point one place off
    let point = all
        .iter()
        .position(|r| n(r) > 4100.0 && r[7].as_f64().unwrap() > 50.0)
        .unwrap();
    let v = all[point][7].as_f64().unwrap();
    all[point][7] = Value::Num((v * 1000.0).round() / 100.0);
    // the name of the line above
    let above = (point + 20..)
        .find(|r| all[*r][2] != all[r - 1][2])
        .unwrap();
    all[above][2] = all[above - 1][2].clone();
    // one line lost, one written by hand
    let lost = all.remove(above + 20);
    let hand = above + 40;
    let date = all[hand][0].clone();
    let own = vec![
        date,
        Value::Null,
        t("by hand"),
        Value::Null,
        t("Front"),
        t("Collected"),
        i(1),
        Value::Num(3.0),
        Value::Null,
        Value::Null,
    ];
    all.insert(hand, own);
    let (f, _) = run(&w, &REGISTER, &all, 120);
    let kinds = |k: MistakeKind| {
        f.mistakes
            .iter()
            .filter(|m| m.kind == k)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        kinds(MistakeKind::DecimalPoint).len(),
        1,
        "{:?}",
        f.mistakes
    );
    assert_eq!(
        kinds(MistakeKind::DecimalPoint)[0].at,
        format!("S!H{}", point + 2)
    );
    assert_eq!(
        kinds(MistakeKind::WrongRow)[0].at,
        format!("S!C{}", above + 2)
    );
    let gone = kinds(MistakeKind::MissingRow);
    assert!(
        gone.len() == 1 && gone[0].explain.contains(&format!("{}", n(&lost))),
        "{gone:?}"
    );
    assert_eq!(kinds(MistakeKind::ExtraRow).len(), 1);
    assert_eq!(f.mistakes.len(), 4, "{:?}", f.mistakes);
}

#[test]
fn a_line_per_day_made_of_many_rows() {
    let w = world(3);
    let heads = [
        ("DAY", None),
        ("LOANS", Some(0)),
        ("ITEMS", Some(0)),
        ("FINES", Some(2)),
        ("TO THE DOOR", Some(0)),
    ];
    let all: Vec<Vec<Value>> = (0..DAYS)
        .filter_map(|n| {
            let l: Vec<&Loan> = w
                .loans
                .iter()
                .filter(|l| l.day == n && !l.void && l.desk != 2)
                .collect();
            let fine: f64 = l.iter().flat_map(|l| &l.lines).map(|x| x.2).sum();
            let items = l.iter().map(|l| l.lines.len()).sum::<usize>();
            let door = l.iter().filter(|l| l.door).count();
            (!l.is_empty()).then(|| {
                vec![
                    Value::Date(day(n)),
                    i(l.len()),
                    i(items),
                    Value::Num((fine * 100.0).round() / 100.0),
                    i(door),
                ]
            })
        })
        .collect();
    let (f, got) = run(&w, &heads, &all, 110);
    let want: Vec<_> = all
        .iter()
        .filter(|r| r[0].as_date().unwrap() >= day(110))
        .cloned()
        .collect();
    compare(&f, &got, &want, 0, &[]);
}

#[test]
fn numbers_nobody_keeps_in_the_database_are_never_claimed() {
    for seed in 4..7 {
        let w = world(seed);
        let mut d = Dice(seed + 1000);
        let mut all = register(&w);
        for r in &mut all {
            r[6] = i(d.next(12) as usize);
            r[7] = Value::Num(d.next(90000) as f64 / 100.0);
            r[3] = t(["yes", "no", "later"][d.next(3) as usize]);
        }
        let (f, _) = run(&w, &REGISTER, &all, 120);
        for c in [3, 6, 7, 9] {
            assert!(
                !matches!(
                    f.fields[c].source,
                    Source::Rule(_) | Source::RuleThenTyped(_)
                ),
                "{}: {}",
                f.fields[c].heading,
                f.fields[c].explain
            );
        }
        assert!(f.mistakes.is_empty(), "{:?}", f.mistakes);
    }
}
