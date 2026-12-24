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
        said.contains("made_on") && said.contains("status"),
        "{said}"
    );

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
        .install(&mut o.engine, &boss(), at(on), &db, vec![again], |_| {})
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

fn old_workbook(region: &model::Region) -> Vec<u8> {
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
                model::Value::Null => {}
                model::Value::Date(d) => {
                    let n = (*d - day("1899-12-30")).num_days() as f64;
                    s.write_with_format(r, c, n, &days).unwrap();
                }
                model::Value::Text(t) => {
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
