//! What the screens promise, checked on a small company built by hand.
mod common;
use app::desk::Refusal;
use common::*;
use serde_json::{json, Value as Json};

fn cell<'a>(d: &'a Json, row: usize, heading: &str) -> &'a Json {
    let c = d["columns"]
        .as_array()
        .unwrap()
        .iter()
        .position(|c| c["heading"] == heading)
        .unwrap();
    &d["rows"][row]["cells"][c]
}
fn key(d: &Json, row: usize) -> Json {
    d["rows"][row]["key"].clone()
}
fn put(d: &Json, row: usize, heading: &str, text: &str) -> Json {
    json!({"day": d["day"], "values": [{"row": key(d, row), "heading": heading, "text": text}]})
}

#[test]
fn proof_shows_examples_exceptions_and_never_calls_a_weak_rule_proved() {
    let mut o = Office::new();
    let p = o.ask(&boss(), "2026-08-10", "proof", json!({})).unwrap();
    let c = |h: &str| {
        p["columns"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["heading"] == h)
            .unwrap()
            .clone()
    };
    assert_eq!(c("PARTY")["verdict"], "proved");
    assert_eq!(c("PARTY")["used"], "db");
    assert_eq!(c("AMOUNT")["verdict"], "check");
    assert_eq!(c("AMOUNT")["used"], "waiting");
    assert_eq!(c("ODD")["verdict"], "unsure");
    assert_eq!(c("ODD")["used"], "waiting");
    assert_eq!(p["rowset"]["used"], true);
    let said = p["rowset"]["explain"].as_str().unwrap();
    assert!(
        said.contains("made on") && said.contains("status"),
        "{said}"
    );
    let exact = p["rowset"]["exact"].as_str().unwrap();
    assert!(exact.contains("made_on is the report date"), "{exact}");

    let a = o
        .ask(
            &boss(),
            "2026-08-10",
            "column",
            json!({"heading": "AMOUNT"}),
        )
        .unwrap();
    assert_eq!(a["rule"], "row.amount");
    assert_eq!(a["checked"]["matched"], 107);
    assert_eq!(a["checked"]["cells"], 108);
    assert_eq!(a["checked"]["exceptions"][0]["at"], "Bills!D22");
    assert_eq!(a["checked"]["exceptions"][0]["book"], 999.0);
    assert_eq!(a["checked"]["examples"].as_array().unwrap().len(), 6);
}

#[test]
fn a_rule_is_used_only_after_a_person_accepts_it_and_undo_takes_it_back() {
    let mut o = Office::new();
    let on = "2026-08-10";
    let d = o.ask(&clerk(), on, "day", json!({"day": on})).unwrap();
    assert_eq!(
        d["rows"].as_array().unwrap().len(),
        2,
        "the cancelled bill is not there"
    );
    assert_eq!(cell(&d, 0, "AMOUNT")["v"], Json::Null);
    assert_eq!(cell(&d, 0, "AMOUNT")["open"], true);
    assert!(matches!(
        o.ask(
            &clerk(),
            on,
            "decide",
            json!({"heading": "AMOUNT", "action": "accept"})
        ),
        Err(Refusal::NotAllowed(_))
    ));
    o.ask(
        &boss(),
        on,
        "decide",
        json!({"heading": "AMOUNT", "action": "accept"}),
    )
    .unwrap();
    let d = o.ask(&clerk(), on, "day", json!({"day": on})).unwrap();
    assert!(cell(&d, 0, "AMOUNT")["v"].is_number());
    assert_eq!(cell(&d, 0, "AMOUNT")["open"], Json::Null);
    o.ask(
        &boss(),
        on,
        "decide",
        json!({"heading": "AMOUNT", "action": "undo"}),
    )
    .unwrap();
    // Rejecting the rows switches the database off for the whole report.
    o.ask(
        &boss(),
        on,
        "decide",
        json!({"heading": "", "action": "reject"}),
    )
    .unwrap();
    let d = o.ask(&clerk(), on, "day", json!({"day": on})).unwrap();
    assert_eq!(d["rows"], json!([]));
    assert_eq!(d["rows_from_db"], false);
}

#[test]
fn a_corrected_rule_is_tried_on_the_old_file_first() {
    let mut o = Office::new();
    let on = "2026-08-10";
    let fix = |rule: &str, lookups: &str| json!({"heading": "PARTY", "action": "correct", "kind": "rule", "rule": rule, "lookups": lookups});
    let t = o
        .ask(
            &boss(),
            on,
            "try_rule",
            fix("upper(q.title)", "q: parties on code = row.party"),
        )
        .unwrap();
    assert_eq!(t["checked"]["matched"], 108, "case does not matter");
    let t = o
        .ask(&boss(), on, "try_rule", fix("row.bill_no", ""))
        .unwrap();
    assert_eq!(t["checked"]["matched"], 0);
    let p = o.ask(&boss(), on, "proof", json!({})).unwrap();
    assert!(
        p["columns"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["decision"].is_null()),
        "trying keeps nothing"
    );
    for (rule, part) in [
        ("z.title", "no lookup called z"),
        ("title", "row.title"),
        ("row.nothing", "nothing"),
    ] {
        let Err(Refusal::Wrong { say, .. }) = o.ask(&boss(), on, "try_rule", fix(rule, "")) else {
            panic!("{rule}")
        };
        assert!(say.contains(part), "{say}");
    }
    o.ask(
        &boss(),
        on,
        "decide",
        fix("upper(q.title)", "q: parties on code = row.party"),
    )
    .unwrap();
    let d = o.ask(&clerk(), on, "day", json!({"day": on})).unwrap();
    let name = cell(&d, 0, "PARTY")["v"].as_str().unwrap().to_string();
    assert_eq!(name, name.to_uppercase());
}

#[test]
fn saved_values_lock_and_only_an_administrator_corrects_with_a_reason() {
    let mut o = Office::new();
    let on = "2026-08-10";
    let d = o.ask(&clerk(), on, "day", json!({"day": on})).unwrap();
    let s = o
        .ask(&clerk(), on, "save", put(&d, 0, "CARTONS", " 12 "))
        .unwrap();
    assert_eq!(s["saved"], 1);
    assert_eq!(cell(&s, 0, "CARTONS")["v"], 12);
    assert_eq!(cell(&s, 0, "CARTONS")["by"], "Clerk");
    assert_eq!(cell(&s, 0, "CARTONS")["open"], Json::Null);
    let Err(Refusal::Wrong { cells, .. }) =
        o.ask(&clerk(), on, "save", put(&d, 0, "CARTONS", "13"))
    else {
        panic!()
    };
    assert!(cells[0]["say"].as_str().unwrap().contains("Already saved"));
    let mut fix = put(&d, 0, "CARTONS", "13");
    fix["reason"] = json!("counted again");
    assert!(matches!(
        o.ask(&clerk(), on, "correct", fix.clone()),
        Err(Refusal::NotAllowed(_))
    ));
    let mut mute = fix.clone();
    mute["reason"] = json!("  ");
    assert!(matches!(
        o.ask(&boss(), on, "correct", mute),
        Err(Refusal::Wrong { .. })
    ));
    let c = o.ask(&boss(), on, "correct", fix).unwrap();
    assert_eq!(cell(&c, 0, "CARTONS")["v"], 13);
    let h = o.ask(&clerk(), on, "history", json!({"day": on})).unwrap();
    assert_eq!(h["events"][0]["kind"], "correction");
    assert_eq!(h["events"][0]["detail"]["before"], 12);
    assert_eq!(h["events"][0]["detail"]["reason"], "counted again");
    assert_eq!(h["events"][1]["kind"], "save");
}

#[test]
fn one_bad_value_stops_the_whole_save() {
    let mut o = Office::new();
    let on = "2026-08-10";
    let d = o.ask(&clerk(), on, "day", json!({"day": on})).unwrap();
    let mut a = put(&d, 0, "CARTONS", "5");
    let more = [("CARTONS", "many"), ("PARTY", "Me"), ("NOPE", "1")];
    for (h, t) in more {
        a["values"]
            .as_array_mut()
            .unwrap()
            .push(json!({"row": key(&d, 1), "heading": h, "text": t}));
    }
    let Err(Refusal::Wrong { cells, .. }) = o.ask(&clerk(), on, "save", a) else {
        panic!()
    };
    assert_eq!(cells.as_array().unwrap().len(), 3);
    let d = o.ask(&clerk(), on, "day", json!({"day": on})).unwrap();
    assert_eq!(cell(&d, 0, "CARTONS")["v"], Json::Null);
}

#[test]
fn late_entry_ends_after_the_days_set() {
    let mut o = Office::new();
    let on = "2026-08-10";
    let d = o.ask(&clerk(), on, "day", json!({"day": on})).unwrap();
    let late = o
        .ask(&clerk(), "2026-08-13", "save", put(&d, 0, "CARTONS", "5"))
        .unwrap();
    assert_eq!(late["door"], "late");
    let closed = o
        .ask(&clerk(), "2026-08-14", "day", json!({"day": on}))
        .unwrap();
    assert_eq!(
        (&closed["door"], &closed["may_type"]),
        (&json!("closed"), &json!(false))
    );
    assert!(matches!(
        o.ask(&clerk(), "2026-08-14", "save", put(&d, 1, "CARTONS", "5")),
        Err(Refusal::Conflict(_))
    ));
    assert!(matches!(
        o.ask(&boss(), "2026-08-14", "save", put(&d, 1, "CARTONS", "5")),
        Err(Refusal::Wrong { .. })
    ));
    let mut a = put(&d, 1, "CARTONS", "5");
    a["reason"] = json!("slip found later");
    o.ask(&boss(), "2026-08-14", "save", a).unwrap();
    let h = o
        .ask(&boss(), "2026-08-14", "history", json!({"day": on}))
        .unwrap();
    let kinds: Vec<_> = h["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["adminEntry", "lateEntry"]);
    // Tomorrow cannot be filled in today, and shows nothing.
    let f = o
        .ask(&boss(), on, "day", json!({"day": "2026-08-11"}))
        .unwrap();
    assert_eq!((&f["door"], &f["rows"]), (&json!("future"), &json!([])));
}

#[test]
fn rows_by_hand_and_rows_left_out() {
    let mut o = Office::new();
    let on = "2026-08-10";
    let d = o.ask(&clerk(), on, "add_row", json!({"day": on})).unwrap();
    let n = d["rows"].as_array().unwrap().len();
    assert_eq!(n, 3);
    assert_eq!(cell(&d, 2, "PARTY")["open"], true, "nobody else knows it");
    let d = o
        .ask(&clerk(), on, "save", put(&d, 2, "PARTY", "Walk-in"))
        .unwrap();
    assert_eq!(cell(&d, 2, "PARTY")["v"], "Walk-in");
    let row = |i: usize, reason: &str, back: bool| json!({"day": on, "row": d["rows"][i]["key"], "reason": reason, "back": back});
    assert!(matches!(
        o.ask(&clerk(), on, "leave_out", row(0, "", false)),
        Err(Refusal::Wrong { .. })
    ));
    let l = o
        .ask(
            &clerk(),
            on,
            "leave_out",
            row(0, "sample, not a sale", false),
        )
        .unwrap();
    assert_eq!(l["rows"][0]["left_out"]["by"], "Clerk");
    let l = o.ask(&clerk(), on, "leave_out", row(0, "", true)).unwrap();
    assert_eq!(l["rows"][0]["left_out"], Json::Null);
    // The row by hand has a saved value: a clerk cannot make it vanish.
    assert!(matches!(
        o.ask(&clerk(), on, "leave_out", row(2, "x", false)),
        Err(Refusal::NotAllowed(_))
    ));
}

#[test]
fn a_changed_column_type_or_a_vanished_row_never_loses_a_typed_value() {
    let mut o = Office::new();
    let on = "2026-08-10";
    let d = o.ask(&clerk(), on, "day", json!({"day": on})).unwrap();
    o.ask(&clerk(), on, "save", put(&d, 0, "REMARK", "=1+1"))
        .unwrap();
    let mut db = (*o.engine.db).clone();
    let status = db.tables[0]
        .columns
        .iter_mut()
        .find(|c| c.name == "status")
        .unwrap();
    status.cells.fill(model::Value::text("X"));
    o.engine.db = std::sync::Arc::new(db);
    let d = o.ask(&clerk(), on, "day", json!({"day": on})).unwrap();
    assert_eq!(d["rows"].as_array().unwrap().len(), 1);
    assert_eq!(d["rows"][0]["gone"], true);
    assert_eq!(cell(&d, 0, "REMARK")["v"], "=1+1");
}

#[test]
fn the_list_of_mistakes_is_safe_to_open_in_excel() {
    let mut o = Office::new();
    let f = o
        .ask(&clerk(), "2026-08-10", "mistakes_file", json!({}))
        .unwrap();
    let text = f["text"].as_str().unwrap();
    assert!(
        text.contains("\"Bills!D22\",\"AMOUNT\",\"999\",\"914.25\""),
        "{text}"
    );
    assert!(text.contains("\"'=The bill says"), "{text}");
}

#[test]
fn a_new_search_keeps_what_people_decided() {
    let mut o = Office::new();
    let on = "2026-08-10";
    o.ask(
        &boss(),
        on,
        "decide",
        json!({"heading": "AMOUNT", "action": "accept"}),
    )
    .unwrap();
    o.ask(
        &boss(),
        on,
        "decide",
        json!({"heading": "PARTY", "action": "reject"}),
    )
    .unwrap();
    let mut again = finding();
    again.rowset.as_mut().unwrap().joins.clear();
    let db = o.engine.db.clone();
    o.desk
        .install(
            &mut o.engine,
            &boss(),
            at(on),
            &db,
            vec![again],
            app::desk::Come::Search,
            |_| {},
        )
        .unwrap();
    let p = o.ask(&boss(), on, "proof", json!({})).unwrap();
    let used = |h: &str| {
        p["columns"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["heading"] == h)
            .unwrap()["used"]
            .clone()
    };
    assert_eq!(used("AMOUNT"), "db");
    assert_eq!(used("PARTY"), "typed");
}

/// The rows of a workbook as the reader sees them.
fn reopened(bytes: &[u8]) -> Vec<Vec<model::Value>> {
    let b = book::read("Bills.xlsx", bytes);
    assert_eq!(b.problem, None);
    let r = book::regions(&[b]).remove(0);
    let cells = |r: model::Record| r.cells.into_iter().map(|c| c.value).collect();
    r.rows.into_iter().map(cells).collect()
}

#[test]
fn generate_adds_the_new_days_below_the_old_rows_and_keeps_those() {
    let mut o = Office::new();
    let region = o.engine.regions[REPORT].clone();
    let old = old_workbook(&region);
    o.engine
        .books
        .insert("Bills.xlsx".into(), std::sync::Arc::new(old.clone()));
    let before = reopened(&old);
    assert_eq!(before.len(), region.rows.len());

    // The old file's own dates stay as they are.
    let d = o
        .ask(&boss(), "2026-08-10", "day", json!({"day": "2026-08-09"}))
        .unwrap();
    assert_eq!(
        (&d["door"], &d["may_type"]),
        (&json!("book"), &json!(false))
    );
    let mut a = put(&d, 0, "REMARK", "x");
    a["day"] = json!("2026-08-09");
    assert!(matches!(
        o.ask(&boss(), "2026-08-10", "save", a),
        Err(Refusal::Conflict(_))
    ));
    let twice = json!({"day": "2026-08-09", "anyway": true});
    assert!(matches!(
        o.ask(&boss(), "2026-08-10", "generate", twice),
        Err(Refusal::Conflict(_))
    ));

    let mut made = vec![];
    for on in ["2026-08-10", "2026-08-11"] {
        let d = o.ask(&clerk(), on, "day", json!({"day": on})).unwrap();
        o.ask(&clerk(), on, "save", put(&d, 0, "CARTONS", "12"))
            .unwrap();
        let q = json!({"report": REPORT, "day": on, "anyway": true});
        let f = match o.desk.call(&mut o.engine, &clerk(), at(on), "generate", &q) {
            Ok(app::desk::Reply::File(f)) => f,
            Ok(_) => panic!("no file"),
            Err(e) => panic!("{}", e.json()),
        };
        assert_eq!(f.name, format!("Bills {on}.xlsx"));
        made = f.bytes;
    }
    let after = reopened(&made);
    assert_eq!(after[..before.len()], before[..]);
    let new = &after[before.len()..];
    let days: Vec<_> = new
        .iter()
        .map(|r| r[0].as_date().unwrap().to_string())
        .collect();
    assert_eq!(
        days,
        [
            "2026-08-10",
            "2026-08-10",
            "2026-08-11",
            "2026-08-11",
            "2026-08-11"
        ]
    );
    assert_eq!(new[0][1], model::Value::text("B-0121"));
    assert_eq!(new[0][5].as_f64(), Some(12.0));
}

/// A database server seen through a copy that was made on one day.
struct Copy {
    inner: app::desk::local::Local,
    made: chrono::NaiveDate,
    can_renew: Option<chrono::NaiveDate>,
    /// The copy is a folder of exports.
    files: bool,
    /// Something of every date changed in the books, seen at this moment.
    touched: Option<chrono::DateTime<chrono::Utc>>,
}
impl app::desk::Engine for Copy {
    fn touched(&mut self, _: chrono::NaiveDate) -> Option<chrono::DateTime<chrono::Utc>> {
        self.touched
    }
    fn rows(
        &mut self,
        rule: &model::RowRule,
        exprs: &[model::Expr],
        when: &app::desk::When,
    ) -> Result<Vec<app::desk::Made>, String> {
        self.inner.rows(rule, exprs, when)
    }
    fn written(
        &mut self,
        sql: &model::WrittenSql,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Result<Vec<app::desk::Made>, String> {
        let f = finding();
        let rule = |h: &str| match &f.fields.iter().find(|x| x.heading == h).unwrap().source {
            model::Source::Rule(e) => e.clone(),
            s => panic!("{h}: {s:?}"),
        };
        let exprs: Vec<_> = sql.columns.iter().map(|c| rule(&c.0)).collect();
        let when = app::desk::When {
            dates: from.iter_days().take_while(|d| *d <= to).collect(),
            days_off: vec![],
            known: None,
        };
        self.inner.rows(&f.rowset.unwrap(), &exprs, &when)
    }
    fn copied(&mut self, _: &model::WrittenSql) -> Option<app::desk::Copied> {
        Some(app::desk::Copied {
            at: at(&self.made.to_string()).at,
            day: self.made,
            files: self.files,
        })
    }
    fn renew(&mut self) -> Result<(), String> {
        self.made = self.can_renew.ok_or("The server is left alone now.")?;
        Ok(())
    }
    fn region(&mut self, id: &str) -> Result<std::sync::Arc<model::Region>, String> {
        self.inner.region(id)
    }
    fn fill(
        &mut self,
        _: &str,
        _: &[app::desk::FillDay],
    ) -> Result<app::desk::Filled, app::desk::NoFile> {
        Ok(app::desk::Filled::default())
    }
}
/// The report with its rows in SQL, read from a copy that was made on 11/08.
fn from_a_copy() -> (app::desk::Desk<app::desk::store::Memory>, Copy) {
    let o = Office::new();
    let mut desk = o.desk;
    let mut e = Copy {
        inner: o.engine,
        made: day("2026-08-11"),
        can_renew: None,
        files: false,
        touched: None,
    };
    let mut f = finding();
    let column = |h: &str| (h.to_string(), h.to_string());
    f.rowset = None;
    f.sql = Some(model::WrittenSql {
        text: "SELECT".into(),
        dialect: "sqlite".into(),
        day: Some("DATE".into()),
        key: vec!["BILL NO".into()],
        columns: ["DATE", "BILL NO", "PARTY"].map(column).to_vec(),
        rows_by_people: false,
    });
    for x in &mut f.fields {
        x.source = match ["DATE", "BILL NO", "PARTY"].contains(&x.heading.as_str()) {
            true => model::Source::Rule(model::Expr::Col {
                alias: model::WrittenSql::ALIAS.into(),
                column: x.heading.clone(),
            }),
            false => model::Source::Typed { why: String::new() },
        };
    }
    let db = e.inner.db.clone();
    let come = app::desk::Come::Definitions;
    desk.install(
        &mut e,
        &boss(),
        at("2026-08-10"),
        &db,
        vec![f],
        come,
        |_| {},
    )
    .unwrap();
    (desk, e)
}
#[test]
fn no_workbook_from_a_copy_made_before_the_date_was_over() {
    let (mut desk, mut e) = from_a_copy();
    let mut ask = |e: &mut Copy, on: &str, method: &str| {
        let a = json!({"report": REPORT, "day": "2026-08-11", "anyway": true});
        match desk.call(e, &clerk(), at(on), method, &a)? {
            app::desk::Reply::Json(j) => Ok::<_, Refusal>(j),
            app::desk::Reply::File(f) => Ok(json!(f.notes)),
        }
    };
    // While the date runs the copy is of today; the person is told that more can come.
    let d = ask(&mut e, "2026-08-11", "day").unwrap();
    assert_eq!(d["copy"]["whole"], false, "{d}");
    assert!(!d["rows"].as_array().unwrap().is_empty(), "{d}");
    // The next day the same copy is not enough, and it cannot be renewed.
    let no = ask(&mut e, "2026-08-12", "generate").unwrap_err();
    let said = no.json()["error"].as_str().unwrap().to_string();
    assert!(
        said.contains("11/08/2026") && said.contains("before this date was over"),
        "{said}"
    );
    let no = ask(&mut e, "2026-08-12", "renew").unwrap_err();
    assert!(matches!(no, Refusal::Conflict(_)), "{no:?}");
    e.can_renew = Some(day("2026-08-12"));
    let d = ask(&mut e, "2026-08-12", "renew").unwrap();
    assert_eq!(d["copy"]["whole"], true, "{d}");
    assert_eq!(ask(&mut e, "2026-08-12", "generate").unwrap(), json!([]));
    // What is in the workbook now does not follow the copy any more.
    let d = ask(&mut e, "2026-08-12", "day").unwrap();
    assert_eq!(d["copy"], Json::Null, "{d}");
}

#[test]
fn exports_of_the_date_itself_do_and_older_ones_do_not() {
    let (mut desk, mut e) = from_a_copy();
    e.files = true;
    let mut ask = |e: &mut Copy, day: &str, method: &str| {
        let a = json!({"report": REPORT, "day": day, "anyway": true});
        match desk.call(e, &clerk(), at("2026-08-12"), method, &a)? {
            app::desk::Reply::Json(j) => Ok::<_, Refusal>(j),
            app::desk::Reply::File(f) => Ok(json!(f.notes)),
        }
    };
    let notes = ask(&mut e, "2026-08-11", "generate").unwrap();
    assert!(
        notes[0]
            .as_str()
            .unwrap()
            .contains("written on this date itself"),
        "{notes}"
    );
    e.made = day("2026-08-09");
    let no = ask(&mut e, "2026-08-10", "generate").unwrap_err();
    let said = no.json()["error"].as_str().unwrap().to_string();
    assert!(
        said.contains("09/08/2026") && said.contains("Export again"),
        "{said}"
    );
}
#[test]
fn a_date_whose_vouchers_changed_later_says_so() {
    let (mut desk, mut e) = from_a_copy();
    e.made = day("2026-08-12");
    e.can_renew = Some(day("2026-08-14"));
    let mut ask = |e: &mut Copy, who: &app::desk::Actor, on: &str, method: &str| {
        let a = json!({"report": REPORT, "day": "2026-08-11", "anyway": true, "reason": "altered"});
        match desk.call(e, who, at(on), method, &a).unwrap() {
            app::desk::Reply::Json(j) => j,
            app::desk::Reply::File(f) => json!(f.notes),
        }
    };
    // a change before the workbook was made is in it
    e.touched = Some(at("2026-08-11").at);
    ask(&mut e, &clerk(), "2026-08-12", "generate");
    assert_eq!(
        ask(&mut e, &clerk(), "2026-08-12", "day")["touched"],
        Json::Null
    );
    e.touched = Some(at("2026-08-13").at);
    let d = ask(&mut e, &clerk(), "2026-08-13", "day");
    assert!(d["touched"].is_string(), "{d}");
    // the new figures are taken, and nothing is left to say
    ask(&mut e, &boss(), "2026-08-14", "refresh");
    assert_eq!(
        ask(&mut e, &clerk(), "2026-08-14", "day")["touched"],
        Json::Null
    );
}

/// The page's own engine, but its finished workbook turns out wrong when it is read back.
struct Careless(app::desk::local::Local);
impl app::desk::Engine for Careless {
    fn rows(
        &mut self,
        rule: &model::RowRule,
        exprs: &[model::Expr],
        when: &app::desk::When,
    ) -> Result<Vec<app::desk::Made>, String> {
        self.0.rows(rule, exprs, when)
    }
    fn region(&mut self, id: &str) -> Result<std::sync::Arc<model::Region>, String> {
        self.0.region(id)
    }
    fn fill(
        &mut self,
        _: &str,
        _: &[app::desk::FillDay],
    ) -> Result<app::desk::Filled, app::desk::NoFile> {
        let fault = check::Fault {
            kind: check::Kind::Value,
            sheet: "Bills".into(),
            cell: "C14".into(),
            say: "“PARTY” should be “Asha & Co”, found nothing.".into(),
        };
        Err(app::desk::NoFile::Stopped(vec![fault; 11]))
    }
}
#[test]
fn a_workbook_that_is_not_right_is_not_handed_over_and_a_record_is_kept() {
    let mut o = Office::new();
    let mut e = Careless(o.engine);
    let q = json!({"report": REPORT, "day": "2026-08-10", "anyway": true});
    let mut call = |method: &str| {
        let r = o.desk.call(&mut e, &clerk(), at("2026-08-10"), method, &q);
        r.map(|r| match r {
            app::desk::Reply::Json(j) => j,
            app::desk::Reply::File(_) => panic!("a file"),
        })
    };
    let no = call("generate").unwrap_err().json();
    let faults = no["faults"].as_array().unwrap();
    assert_eq!(
        faults[0],
        "Sheet “Bills”, cell C14: “PARTY” should be “Asha & Co”, found nothing."
    );
    assert_eq!(
        (faults.len(), &faults[8]),
        (9, &json!("… and 3 more like these."))
    );
    // The day is as it was: it was not generated.
    assert_eq!(call("day").unwrap()["generated"], Json::Null);
    let kept = call("history").unwrap().to_string();
    assert!(
        kept.contains("generateStopped") && kept.contains("C14"),
        "{kept}"
    );
    assert!(!kept.contains("Asha"), "{kept}");
}
