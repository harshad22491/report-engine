use chrono::NaiveDate;
use eval::*;
use model::*;

fn d(s: &str) -> NaiveDate {
    s.parse().unwrap()
}
fn t(s: &str) -> Value {
    Value::text(s)
}
fn day(s: &str) -> Value {
    Value::Date(d(s))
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
fn c(a: &str, b: &str) -> Expr {
    Expr::Col {
        alias: a.into(),
        column: b.into(),
    }
}
fn k(v: Value) -> Expr {
    Expr::Const(v)
}
fn call(f: Func, args: Vec<Expr>) -> Expr {
    Expr::Call { f, args }
}
fn cmp(a: Expr, op: Op, b: Expr) -> Pred {
    Pred::Cmp {
        left: Box::new(a),
        op,
        right: Box::new(b),
    }
}
fn shop() -> Database {
    let orders = Table {
        name: "orders".into(),
        rows: 5,
        columns: vec![
            col(
                "id",
                Kind::Int,
                true,
                [3, 1, 2, 4, 5].map(Value::Int).to_vec(),
            ),
            col(
                "party",
                Kind::Text,
                false,
                vec![t("b01  "), t("A01"), t("A01"), t("  "), t("Z9")],
            ),
            col(
                "made",
                Kind::DateTime,
                false,
                [
                    "2026-07-03",
                    "2026-07-04",
                    "2026-07-05",
                    "2026-07-06",
                    "2026-07-06",
                ]
                .map(|s| Value::DateTime(d(s).and_hms_opt(10, 0, 0).unwrap()))
                .to_vec(),
            ),
            col(
                "status",
                Kind::Text,
                false,
                vec![t("C"), Value::Null, t("open"), t("OPEN "), t("x")],
            ),
        ],
    };
    let lines = Table {
        name: "lines".into(),
        rows: 5,
        columns: vec![
            col(
                "order_id",
                Kind::Text,
                false,
                ["001", "1", "3", "3", "oops"].map(t).to_vec(),
            ),
            col(
                "no",
                Kind::Int,
                false,
                [2, 1, 1, 2, 1].map(Value::Int).to_vec(),
            ),
            col(
                "qty",
                Kind::Num,
                false,
                vec![
                    Value::Num(0.1),
                    Value::Num(0.2),
                    Value::Num(1.005),
                    Value::Null,
                    Value::Num(9.0),
                ],
            ),
            col(
                "item",
                Kind::Text,
                false,
                ["Pin", "pin ", "Cap", "Axe", "Q"].map(t).to_vec(),
            ),
        ],
    };
    let party = Table {
        name: "party".into(),
        rows: 4,
        columns: vec![
            col(
                "code",
                Kind::Text,
                false,
                ["B01", "a01", "a01", ""].map(t).to_vec(),
            ),
            col(
                "name",
                Kind::Text,
                false,
                ["Bee", "Old", "New", "Nobody"].map(t).to_vec(),
            ),
            col(
                "rev",
                Kind::Int,
                false,
                [1, 1, 2, 1].map(Value::Int).to_vec(),
            ),
        ],
    };
    Database {
        tables: vec![orders, lines, party],
        declared_links: vec![],
    }
}
fn rule(window: Window) -> RowRule {
    RowRule {
        table: "orders".into(),
        joins: vec![Join {
            alias: "p".into(),
            table: "party".into(),
            on: vec![("code".into(), c("row", "party"))],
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
fn lines_of(f: AggFunc, of: &str) -> Expr {
    Expr::Agg {
        f,
        of: Box::new(c("child", of)),
        filter: Pred::True,
        over: Some(Box::new(Over {
            table: "lines".into(),
            on: vec![("order_id".into(), c("row", "id"))],
            joins: vec![],
            order_by: vec![(c("child", "no"), false)],
        })),
    }
}
fn period(a: &str, b: &str) -> Period {
    Period {
        from: d(a),
        to: d(b),
    }
}

#[test]
fn lookups_folds_and_blanks() {
    let db = shop();
    let fields = [
        c("row", "id"),
        c("p", "name"),
        lines_of(AggFunc::Sum, "qty"),
        lines_of(AggFunc::JoinText, "item"),
        lines_of(AggFunc::First, "item"),
        lines_of(AggFunc::Count, "qty"),
        call(
            Func::Round,
            vec![lines_of(AggFunc::Max, "qty"), k(Value::Int(2))],
        ),
    ];
    let r = rows(
        &db,
        &rule(Window::Same),
        &fields,
        period("2026-07-03", "2026-07-06"),
        &Opts::default(),
    )
    .unwrap();
    let show: Vec<String> = r
        .iter()
        .map(|r| {
            format!(
                "{} {:?}",
                r.date,
                r.values
                    .iter()
                    .map(|v| match semantics::cast(v, semantics::Ty::Text) {
                        Value::Text(t) => t.to_string(),
                        _ => "-".into(),
                    })
                    .collect::<Vec<_>>()
            )
        })
        .collect();
    assert_eq!(
        show,
        [
            r#"2026-07-03 ["3", "Bee", "1.005", "Cap, Axe", "Cap", "1", "1.01"]"#,
            r#"2026-07-04 ["1", "New", "0.3", "pin", "pin", "2", "0.2"]"#,
            r#"2026-07-05 ["2", "New", "-", "-", "-", "0", "-"]"#,
            r#"2026-07-06 ["4", "-", "-", "-", "-", "0", "-"]"#,
            r#"2026-07-06 ["5", "-", "-", "-", "-", "0", "-"]"#,
        ]
    );
    // 0.1 + 0.2 is 0.3 here.
    let ctx = Ctx::new(&db);
    let set = ctx
        .row_set(
            &rule(Window::Same),
            period("2026-07-01", "2026-07-31"),
            &Opts::default(),
        )
        .unwrap();
    let m = set
        .mask(&cmp(
            lines_of(AggFunc::Sum, "qty"),
            Op::Eq,
            k(Value::Num(0.3)),
        ))
        .unwrap();
    assert_eq!(m.ones().collect::<Vec<_>>(), [1]);
    let m = set
        .mask(&cmp(c("row", "status"), Op::Ne, k(t("Open"))))
        .unwrap();
    assert_eq!(m.count(), 3, "a blank status is not `open`");
}

#[test]
fn windows() {
    let db = shop();
    let days = |w, a, b| -> Vec<(String, Value)> {
        rows(
            &db,
            &rule(w),
            &[c("row", "id")],
            period(a, b),
            &Opts::default(),
        )
        .unwrap()
        .into_iter()
        .map(|r| (r.date.format("%d").to_string(), r.values[0].clone()))
        .collect()
    };
    // 5 July 2026 is a Sunday: Monday takes Saturday and Sunday.
    let v = days(Window::PreviousWorkingDays, "2026-07-04", "2026-07-07");
    let want = [("04", 3), ("06", 1), ("06", 2), ("07", 4), ("07", 5)];
    assert_eq!(v, want.map(|(d, i)| (d.to_string(), Value::Int(i))));
    assert_eq!(
        days(Window::Offset(-1), "2026-07-05", "2026-07-05").len(),
        1
    );
    assert_eq!(days(Window::UpTo, "2026-07-04", "2026-07-05").len(), 2 + 3);
    assert_eq!(days(Window::SameMonth, "2026-07-01", "2026-07-01").len(), 5);
    assert_eq!(
        days(Window::MonthToDate, "2026-07-31", "2026-08-01").len(),
        5
    );
}

#[test]
fn groups() {
    let db = shop();
    let mut r = rule(Window::SameMonth);
    r.group_by = vec![c("row", "party")];
    let n = Expr::Agg {
        f: AggFunc::Count,
        of: Box::new(k(Value::Int(1))),
        filter: Pred::True,
        over: None,
    };
    let q = Expr::Agg {
        f: AggFunc::Sum,
        of: Box::new(lines_of(AggFunc::Sum, "qty")),
        filter: cmp(c("row", "status"), Op::Eq, k(Value::Null)),
        over: None,
    };
    let v = rows(
        &db,
        &r,
        &[c("row", "party"), n.clone(), q],
        period("2026-07-31", "2026-07-31"),
        &Opts::default(),
    )
    .unwrap();
    let got: Vec<_> = v
        .iter()
        .map(|r| (r.values[0].clone(), r.values[1].clone()))
        .collect();
    assert_eq!(
        got,
        [
            (Value::Null, Value::Int(1)),
            (t("A01"), Value::Int(2)),
            (t("b01"), Value::Int(1)),
            (t("Z9"), Value::Int(1))
        ]
    );
    assert!(semantics::same(&v[1].values[2], &Value::Num(0.3)));
    r.having = cmp(n, Op::Gt, k(Value::Int(1)));
    let v = rows(
        &db,
        &r,
        &[c("row", "party")],
        period("2026-07-31", "2026-07-31"),
        &Opts::default(),
    )
    .unwrap();
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].base, Base::Group(vec![1, 2]));
    assert!(rows(
        &db,
        &r,
        &[c("row", "id")],
        period("2026-07-31", "2026-07-31"),
        &Opts::default()
    )
    .is_err());
}

#[test]
fn meanings() {
    use semantics::*;
    assert_eq!(round(1.005, 2), 1.01);
    assert_eq!(round(-2.5, 0), -3.0);
    assert_eq!(round(1250.0, -2), 1300.0);
    assert_eq!(num_text(12.50), "12.5");
    assert_eq!(num_text(-0.0000001), "0");
    assert!(same(&t("0012"), &Value::Int(12)));
    assert!(!same(&t("0012"), &t("12")));
    assert!(same(&t("  "), &Value::Null));
    assert!(same(&day("2026-07-31"), &t("31/07/2026")));
    assert!(same(&day("2026-07-31"), &Value::Int(20260731)));
    assert!(!same(&t("abc"), &Value::Int(0)));
    assert!(same_shown(&Value::Num(1.23), &Value::Num(1.2345), Some(2)));
    let long: String = "x".repeat(20);
    assert!(same(&t(&long.to_uppercase()), &t(&(long + "  "))));
}
