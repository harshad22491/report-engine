//! Tables are made when the test runs; the right answers are worked out again the slow, plain way.
use chrono::{Datelike, Days, NaiveDate, Weekday};
use eval::semantics::{self, same};
use eval::*;
use model::*;

fn start() -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, 1, 29).unwrap()
}
fn on(k: usize) -> NaiveDate {
    start() + Days::new(k as u64)
}
fn col(name: &str, kind: Kind, pk: bool, cells: Vec<Value>) -> Column {
    Column {
        name: name.into(),
        kind,
        primary_key: pk,
        cells,
        ..Default::default()
    }
}
fn table(name: &str, columns: Vec<Column>) -> Table {
    Table {
        name: name.into(),
        rows: columns[0].cells.len(),
        columns,
    }
}
fn c(a: &str, b: &str) -> Expr {
    Expr::Col {
        alias: a.into(),
        column: b.into(),
    }
}
fn k(v: Value) -> Expr {
    Expr::Const(v)
}
fn cmp(a: Expr, op: Op, b: Expr) -> Pred {
    Pred::Cmp {
        left: Box::new(a),
        op,
        right: Box::new(b),
    }
}
const HEADS: usize = 60;
const LINES: usize = 150;
const CODES: usize = 5;
/// The code as different hands write it: case and spaces vary, every sixth is blank.
fn code(i: usize) -> String {
    let c = format!("k{}", i % CODES);
    match i % 6 {
        0 => c,
        1 => c.to_uppercase(),
        2 => format!("{c}   "),
        5 => "  ".into(),
        _ => c,
    }
}
fn blank_code(i: usize) -> bool {
    i % 6 == 5
}
fn day_of(i: usize) -> usize {
    i * 7 % 20
}
fn qty(j: usize) -> f64 {
    j as f64 / 10.0
}
/// Heads point at codes (two revisions each); lines point at heads by a text with zeros in front.
fn made() -> Database {
    let int = |v: usize| Value::Int(v as i64);
    Database {
        tables: vec![
            table(
                "heads",
                vec![
                    col("id", Kind::Int, true, (0..HEADS).rev().map(int).collect()),
                    col(
                        "code",
                        Kind::Text,
                        false,
                        (0..HEADS).rev().map(|i| Value::text(code(i))).collect(),
                    ),
                    col(
                        "made",
                        Kind::DateTime,
                        false,
                        (0..HEADS)
                            .rev()
                            .map(|i| {
                                Value::DateTime(
                                    on(day_of(i)).and_hms_opt(i as u32 % 24, 0, 0).unwrap(),
                                )
                            })
                            .collect(),
                    ),
                ],
            ),
            table(
                "lines",
                vec![
                    col(
                        "head",
                        Kind::Text,
                        false,
                        (0..LINES)
                            .map(|j| Value::text(format!("{:04}", j % HEADS)))
                            .collect(),
                    ),
                    col("no", Kind::Int, false, (0..LINES).map(int).collect()),
                    col(
                        "qty",
                        Kind::Num,
                        false,
                        (0..LINES).map(|j| Value::Num(qty(j))).collect(),
                    ),
                ],
            ),
            table(
                "codes",
                vec![
                    col(
                        "code",
                        Kind::Text,
                        false,
                        (0..2 * CODES)
                            .map(|i| Value::text(format!("K{}", i % CODES)))
                            .collect(),
                    ),
                    col(
                        "rev",
                        Kind::Int,
                        false,
                        (0..2 * CODES).map(|i| int(i / CODES)).collect(),
                    ),
                    col(
                        "name",
                        Kind::Text,
                        false,
                        (0..2 * CODES)
                            .map(|i| Value::text(format!("n{i}")))
                            .collect(),
                    ),
                ],
            ),
        ],
        declared_links: vec![],
    }
}
fn rule(window: Window) -> RowRule {
    RowRule {
        table: "heads".into(),
        joins: vec![Join {
            alias: "p".into(),
            table: "codes".into(),
            on: vec![("code".into(), c("row", "code"))],
            filter: Pred::True,
            pick: vec![("rev".into(), true)],
            required: false,
        }],
        filter: Pred::True,
        group_by: vec![],
        having: Pred::True,
        day: Some(DayRule {
            date: c("row", "made"),
            window,
        }),
        order_by: vec![],
    }
}
fn lines(f: AggFunc, of: &str) -> Expr {
    Expr::Agg {
        f,
        of: Box::new(c("child", of)),
        filter: Pred::True,
        over: Some(Box::new(Over {
            table: "lines".into(),
            on: vec![("head".into(), c("row", "id"))],
            joins: vec![],
            order_by: vec![(c("child", "no"), false)],
        })),
    }
}
fn all_days() -> Period {
    Period {
        from: start(),
        to: on(40),
    }
}

#[test]
fn lookups_folds_and_blanks() {
    let db = made();
    let fields = [
        c("row", "id"),
        c("p", "name"),
        lines(AggFunc::Sum, "qty"),
        lines(AggFunc::First, "no"),
        lines(AggFunc::Last, "no"),
        lines(AggFunc::Count, "no"),
    ];
    let got = rows(
        &db,
        &rule(Window::Same),
        &fields,
        all_days(),
        &Opts::default(),
    )
    .unwrap();
    assert_eq!(got.len(), HEADS);
    for r in &got {
        let i = r.values[0].as_f64().unwrap() as usize;
        let mine: Vec<usize> = (0..LINES).filter(|j| j % HEADS == i).collect();
        assert_eq!(r.date, on(day_of(i)));
        let name = if blank_code(i) {
            Value::Null
        } else {
            Value::text(format!("n{}", i % CODES + CODES))
        };
        assert_eq!(
            r.values[1], name,
            "the latest revision, or nothing for a blank code"
        );
        assert!(same(
            &r.values[2],
            &Value::Num(mine.iter().map(|j| qty(*j)).sum())
        ));
        assert!(same(&r.values[3], &Value::Int(mine[0] as i64)));
        assert!(same(
            &r.values[4],
            &Value::Int(*mine.last().unwrap() as i64)
        ));
        assert!(same(&r.values[5], &Value::Int(mine.len() as i64)));
    }
    let order: Vec<_> = got
        .iter()
        .map(|r| (r.date, r.values[0].as_f64().unwrap() as i64))
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "by date, then key");

    let ctx = Ctx::new(&db);
    let set = ctx
        .row_set(&rule(Window::Same), all_days(), &Opts::default())
        .unwrap();
    let ne = set
        .mask(&cmp(c("row", "code"), Op::Ne, k(Value::text("K1"))))
        .unwrap();
    let want = (0..HEADS)
        .filter(|&i| blank_code(i) || i % CODES != 1)
        .count();
    assert_eq!(ne.count(), want, "a blank code is not that code");
}

#[test]
fn windows() {
    let db = made();
    let opts = Opts {
        weekly_off: vec![Weekday::Sun],
        holidays: vec![on(9)],
        dates: None,
    };
    let works = |d: NaiveDate| d.weekday() != Weekday::Sun && d != on(9);
    type Belongs<'t> = &'t dyn Fn(NaiveDate, NaiveDate) -> bool;
    let month = |x: NaiveDate, d: NaiveDate| (x.year(), x.month()) == (d.year(), d.month());
    let previous = |x: NaiveDate, d: NaiveDate| {
        // Works on d, and nobody worked on the days between the row's date and d.
        works(d)
            && x < d
            && x.iter_days()
                .skip(1)
                .take_while(|y| *y < d)
                .all(|y| !works(y))
    };
    let cases: Vec<(Window, Belongs)> = vec![
        (Window::Same, &|x, d| x == d),
        (Window::Offset(-1), &|x, d| x + Days::new(1) == d),
        (Window::PreviousWorkingDays, &previous),
        (Window::SameMonth, &month),
        (Window::MonthToDate, &|x, d| {
            (x.year(), x.month()) == (d.year(), d.month()) && x <= d
        }),
        (Window::UpTo, &|x, d| x <= d),
    ];
    for (w, belongs) in cases {
        let got = rows(&db, &rule(w.clone()), &[c("row", "id")], all_days(), &opts).unwrap();
        let mut got: Vec<(NaiveDate, usize)> = got
            .iter()
            .map(|r| (r.date, r.values[0].as_f64().unwrap() as usize))
            .collect();
        got.sort();
        let mut want: Vec<(NaiveDate, usize)> = (0..=40)
            .flat_map(|d| {
                (0..HEADS)
                    .filter(move |&i| belongs(on(day_of(i)), on(d)))
                    .map(move |i| (on(d), i))
            })
            .collect();
        want.sort();
        assert_eq!(got, want, "{w:?}");
    }
}

#[test]
fn groups() {
    let db = made();
    let mut r = rule(Window::SameMonth);
    r.group_by = vec![c("row", "code")];
    let n = Expr::Agg {
        f: AggFunc::Count,
        of: Box::new(k(Value::Int(1))),
        filter: Pred::True,
        over: None,
    };
    let total = Expr::Agg {
        f: AggFunc::Sum,
        of: Box::new(lines(AggFunc::Sum, "qty")),
        filter: Pred::True,
        over: None,
    };
    let last = Period {
        from: on(10),
        to: on(10),
    };
    let of = |g: Option<usize>| -> Vec<usize> {
        (0..HEADS)
            .filter(|&i| on(day_of(i)).month() == on(10).month())
            .filter(|&i| {
                if blank_code(i) {
                    g.is_none()
                } else {
                    g == Some(i % CODES)
                }
            })
            .collect()
    };
    let got = rows(
        &db,
        &r,
        &[c("row", "code"), n.clone(), total],
        last,
        &Opts::default(),
    )
    .unwrap();
    assert_eq!(
        got.len(),
        CODES + 1,
        "spellings of one code are one group, blanks another"
    );
    for (row, g) in got
        .iter()
        .zip(std::iter::once(None).chain((0..CODES).map(Some)))
    {
        let heads = of(g);
        let key = g.map_or(Value::Null, |g| Value::text(format!("k{g}")));
        assert!(same(&row.values[0], &key));
        assert!(same(&row.values[1], &Value::Int(heads.len() as i64)));
        let sum = (0..LINES)
            .filter(|j| heads.contains(&(j % HEADS)))
            .map(qty)
            .sum();
        assert!(same(&row.values[2], &Value::Num(sum)));
    }
    let most = of(Some(1)).len() as i64;
    r.having = cmp(n, Op::Gt, k(Value::Int(most)));
    let some = rows(&db, &r, &[c("row", "code")], last, &Opts::default()).unwrap();
    let want = std::iter::once(None)
        .chain((0..CODES).map(Some))
        .filter(|g| of(*g).len() as i64 > most)
        .count();
    assert_eq!(some.len(), want);
    assert!(rows(&db, &r, &[c("row", "id")], last, &Opts::default()).is_err());
}

#[test]
fn meanings() {
    use semantics::*;
    let t = |s: &str| Value::text(s);
    assert_eq!(round(1.005, 2), 1.01);
    assert_eq!(round(-2.5, 0), -3.0);
    assert_eq!(round(1250.0, -2), 1300.0);
    assert_eq!(num_text(12.50), "12.5");
    assert_eq!(num_text(-0.0000001), "0");
    assert!(same(&Value::Num(0.1 + 0.2), &Value::Num(0.3)));
    assert!(same(&t("0012"), &Value::Int(12)));
    assert!(!same(&t("0012"), &t("12")));
    assert!(same(&t("  "), &Value::Null));
    let d = Value::Date(start());
    for f in ["%Y-%m-%d", "%Y%m%d", "%d/%m/%Y", "%d.%m.%Y"] {
        assert!(same(&d, &t(&start().format(f).to_string())), "{f}");
    }
    assert!(!same(&t("abc"), &Value::Int(0)));
    assert!(same_shown(&Value::Num(1.23), &Value::Num(1.2345), Some(2)));
    let long: String = "x".repeat(20);
    assert!(same(&t(&long.to_uppercase()), &t(&(long + "  "))));
}
