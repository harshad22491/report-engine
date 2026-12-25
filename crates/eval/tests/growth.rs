//! Totals up to a day (this month, this year, since the last one) whose rows are found by conditions alone:
//! right against a plain count, and no pairing of every row with every row.
//! `RE_ROWS` and `RE_SHAPE` measure one shape at one size: time, and the most memory the process had.
use chrono::{Datelike, Days, NaiveDate};
use eval::semantics::same;
use model::*;

struct Made {
    db: Database,
    /// person, place, day, amount
    visits: Vec<(Option<u32>, u32, Option<NaiveDate>, Option<f64>)>,
    bills: Vec<(u32, NaiveDate)>,
}
/// Four visits a month per person, some twice on a day, some without a person, a day or an amount.
fn made(n: usize) -> Made {
    let mut x = 88172645463325252u64;
    let mut below = move |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        ((x >> 16) % n as u64) as usize
    };
    let first = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let people = n / 48 + 1;
    let visits: Vec<_> = (0..n)
        .map(|_| {
            (
                (below(40) > 0).then(|| below(people) as u32),
                below(20) as u32,
                (below(40) > 0).then(|| first + Days::new(below(366) as u64)),
                (below(40) > 0).then(|| below(100_000) as f64 / 100.0),
            )
        })
        .collect();
    let bills: Vec<_> = (0..n / 5)
        .map(|_| (below(people) as u32, first + Days::new(below(366) as u64)))
        .collect();
    let col = |name: &str, kind, cells| Column {
        name: name.into(),
        kind,
        primary_key: name == "id",
        cells,
        ..Default::default()
    };
    let ids = |n: usize| (0..n).map(|i| Value::Int(i as i64)).collect();
    let day = |d: Option<NaiveDate>| d.map_or(Value::Null, Value::Date);
    let person = |p: u32| Value::text(format!("P{p:05}"));
    let table = |name: &str, columns: Vec<Column>| Table {
        name: name.into(),
        rows: columns[0].cells.len(),
        columns,
    };
    let db = Database {
        tables: vec![
            table(
                "visits",
                vec![
                    col("id", Kind::Int, ids(n)),
                    col(
                        "person",
                        Kind::Text,
                        visits
                            .iter()
                            .map(|v| v.0.map_or(Value::Null, person))
                            .collect(),
                    ),
                    col(
                        "place",
                        Kind::Int,
                        visits.iter().map(|v| Value::Int(v.1 as i64)).collect(),
                    ),
                    col("on", Kind::Date, visits.iter().map(|v| day(v.2)).collect()),
                    col(
                        "amount",
                        Kind::Num,
                        visits
                            .iter()
                            .map(|v| v.3.map_or(Value::Null, Value::Num))
                            .collect(),
                    ),
                ],
            ),
            table(
                "bills",
                vec![
                    col("id", Kind::Int, ids(n / 5)),
                    col(
                        "person",
                        Kind::Text,
                        bills.iter().map(|b| person(b.0)).collect(),
                    ),
                    col(
                        "on",
                        Kind::Date,
                        bills.iter().map(|b| Value::Date(b.1)).collect(),
                    ),
                ],
            ),
        ],
        declared_links: vec![],
    };
    Made { db, visits, bills }
}
fn c(alias: &str, column: &str) -> Expr {
    Expr::Col {
        alias: alias.into(),
        column: column.into(),
    }
}
fn call(f: Func, of: Expr) -> Expr {
    Expr::Call { f, args: vec![of] }
}
fn is(left: Expr, op: Op, right: Expr) -> Pred {
    Pred::Cmp {
        left: Box::new(left),
        op,
        right: Box::new(right),
    }
}
fn total(f: AggFunc, table: &str, of: Expr, filter: Vec<Pred>) -> Expr {
    Expr::Agg {
        f,
        of: Box::new(of),
        filter: Pred::All(filter),
        over: Some(Box::new(Over {
            table: table.into(),
            on: vec![],
            joins: vec![],
            order_by: vec![],
        })),
    }
}
fn both(column: &str) -> Pred {
    is(c("child", column), Op::Eq, c("row", column))
}
fn part(f: Func) -> Pred {
    is(call(f, c("child", "on")), Op::Eq, call(f, c("row", "on")))
}
fn until() -> Pred {
    is(c("child", "on"), Op::Le, c("row", "on"))
}
/// The last bill of the person before the day.
fn last_bill() -> Expr {
    total(
        AggFunc::Max,
        "bills",
        c("child", "on"),
        vec![both("person"), is(c("child", "on"), Op::Lt, c("row", "on"))],
    )
}
const SHAPES: [&str; 4] = ["month", "year", "since", "all"];
fn conditions(shape: &str) -> Vec<Pred> {
    match shape {
        "month" => vec![both("person"), part(Func::Year), part(Func::Month), until()],
        "year" => vec![both("place"), part(Func::Year), until()],
        "since" => vec![
            both("person"),
            is(c("child", "on"), Op::Gt, last_bill()),
            until(),
        ],
        _ => vec![
            is(
                c("child", "on"),
                Op::Ge,
                Expr::Call {
                    f: Func::AddDays,
                    args: vec![c("row", "on"), Expr::Const(Value::Int(-30))],
                },
            ),
            until(),
        ],
    }
}
fn holds(m: &Made, shape: &str, row: usize, child: usize, last: Option<NaiveDate>) -> bool {
    let (r, k) = (&m.visits[row], &m.visits[child]);
    let same_year = r.2.map(|d| d.year()) == k.2.map(|d| d.year());
    let same_month = r.2.map(|d| d.month()) == k.2.map(|d| d.month());
    let (Some(on), Some(at)) = (r.2, k.2) else {
        return false;
    };
    at <= on
        && match shape {
            "month" => r.0 == k.0 && same_year && same_month,
            "year" => r.1 == k.1 && same_year,
            "since" => r.0 == k.0 && last.is_some_and(|l| at > l),
            _ => at >= on - Days::new(30),
        }
}
fn run(m: &Made, shape: &str) -> Vec<eval::Row> {
    let fields = [
        (AggFunc::Sum, c("child", "amount")),
        (AggFunc::Count, Expr::Const(Value::Int(1))),
        (AggFunc::Max, c("child", "amount")),
        (AggFunc::CountDistinct, c("child", "person")),
    ]
    .map(|(f, of)| total(f, "visits", of, conditions(shape)));
    let rule = RowRule {
        table: "visits".into(),
        joins: vec![],
        filter: Pred::True,
        group_by: vec![],
        having: Pred::True,
        day: None,
        order_by: vec![],
    };
    let day = NaiveDate::from_ymd_opt(2024, 12, 31).unwrap();
    let period = Period { from: day, to: day };
    eval::rows(&m.db, &rule, &fields, period, &Default::default()).unwrap()
}

#[test]
fn totals_up_to_a_day() {
    let m = made(1500);
    for shape in SHAPES {
        for (i, row) in run(&m, shape).iter().enumerate() {
            let on = m.visits[i].2;
            let last = m
                .bills
                .iter()
                .filter(|b| Some(b.0) == m.visits[i].0 && on.is_some_and(|d| b.1 < d))
                .map(|b| b.1)
                .max();
            let hit: Vec<_> = (0..m.visits.len())
                .filter(|&k| holds(&m, shape, i, k, last))
                .map(|k| &m.visits[k])
                .collect();
            let of: Vec<f64> = hit.iter().filter_map(|v| v.3).collect();
            let mut people: Vec<u32> = hit.iter().filter_map(|v| v.0).collect();
            people.sort_unstable();
            people.dedup();
            let or_blank = |x: f64| {
                if of.is_empty() {
                    Value::Null
                } else {
                    Value::Num(x)
                }
            };
            let want = [
                or_blank(of.iter().sum()),
                Value::Int(hit.len() as i64),
                or_blank(of.iter().copied().fold(f64::MIN, f64::max)),
                Value::Int(people.len() as i64),
            ];
            for (a, b) in row.values.iter().zip(&want) {
                assert!(same(a, b), "{shape} row {i}: {:?} not {want:?}", row.values);
            }
        }
    }
}
/// Paired one with one, these would be 1.6 billion pairs for every figure.
#[test]
fn many_rows() {
    let set = |name: &str| std::env::var(name).ok();
    let n = set("RE_ROWS").map_or(40_000, |v| v.parse().unwrap());
    let m = made(n);
    for shape in SHAPES {
        if set("RE_SHAPE").is_some_and(|s| s != shape) {
            continue;
        }
        let start = std::time::Instant::now();
        assert_eq!(run(&m, shape).len(), n);
        let peak = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| Some(s.lines().find(|l| l.starts_with("VmHWM"))?.to_string()));
        println!(
            "{shape} {n}: {:?} {}",
            start.elapsed(),
            peak.unwrap_or_default()
        );
    }
}
