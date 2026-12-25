//! The local app from outside: who may ask, sign-in, roles, one company per folder, set up to daily work.
//! Everything it needs is made while it runs, in a temporary folder.
#![cfg(feature = "server")]
mod common;
use app::server::{http, office::Office};
use axum::body::{to_bytes, Body};
use axum::http::{header, Request, StatusCode};
use serde_json::{json, Value as Json};
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceExt;

const PORT: u16 = 4870;
struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("report-engine-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Folder(p)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
struct Client {
    app: axum::Router,
    office: Arc<Office>,
    cookie: String,
}
impl Client {
    fn new(dir: &Folder) -> Self {
        let office = Arc::new(Office::open(&dir.0.join("company")).unwrap());
        let app = http::router(http::App {
            office: office.clone(),
            port: PORT,
        });
        Client {
            app,
            office,
            cookie: String::new(),
        }
    }
    fn request(&self, path: &str, body: impl Into<Body>) -> Request<Body> {
        Request::post(path)
            .header(header::HOST, format!("127.0.0.1:{PORT}"))
            .header(header::ORIGIN, format!("http://127.0.0.1:{PORT}"))
            .header("x-requested-by", "report-engine")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, &self.cookie)
            .body(body.into())
            .unwrap()
    }
    async fn send(&mut self, r: Request<Body>) -> (StatusCode, Vec<u8>) {
        let a = self.app.clone().oneshot(r).await.unwrap();
        if let Some(c) = a.headers().get(header::SET_COOKIE) {
            let c = c.to_str().unwrap();
            assert!(
                c.contains("HttpOnly") && c.contains("SameSite=Strict"),
                "{c}"
            );
            self.cookie = c.split(';').next().unwrap().into();
        }
        let s = a.status();
        (s, to_bytes(a.into_body(), 1 << 26).await.unwrap().to_vec())
    }
    async fn ask(&mut self, path: &str, a: Json) -> (u16, Json) {
        let r = self.request(path, a.to_string());
        let (s, b) = self.send(r).await;
        (s.as_u16(), serde_json::from_slice(&b).unwrap_or(Json::Null))
    }
    async fn ok(&mut self, path: &str, a: Json) -> Json {
        let (s, j) = self.ask(path, a).await;
        assert_eq!(s, 200, "{path}: {j}");
        j
    }
    async fn start(dir: &Folder) -> Self {
        let mut c = Client::new(dir);
        c.ok(
            "/api/first",
            json!({"company": "Test & Sons", "name": "Boss", "password": "correct horse"}),
        )
        .await;
        c
    }
}

#[tokio::test]
async fn only_the_apps_own_page_may_ask() {
    let dir = Folder::new("gate");
    let mut c = Client::start(&dir).await;
    let cases: [(&str, &str, bool); 5] = [
        ("host", "evil.example:4870", false),
        ("host", "127.0.0.1:9999", false),
        ("origin", "http://evil.example", false),
        ("origin", "null", false),
        ("sec-fetch-site", "cross-site", false),
    ];
    for (k, v, _) in cases {
        let mut r = c.request("/api/desk/status", "{}");
        r.headers_mut().insert(k, v.parse().unwrap());
        assert_eq!(c.send(r).await.0, StatusCode::FORBIDDEN, "{k}: {v}");
    }
    let mut r = c.request("/api/desk/status", "{}");
    r.headers_mut().remove("x-requested-by");
    assert_eq!(c.send(r).await.0, StatusCode::FORBIDDEN);
    let mut r = c.request("/api/desk/status", "{}");
    r.headers_mut().remove("host");
    assert_eq!(c.send(r).await.0, StatusCode::FORBIDDEN);
    assert_eq!(c.ask("/api/desk/status", json!({})).await.0, 200);
    let page = Request::get("/")
        .header("host", format!("localhost:{PORT}"))
        .body(Body::empty())
        .unwrap();
    let a = c.app.clone().oneshot(page).await.unwrap();
    assert_eq!(a.status(), 200);
    assert_eq!(a.headers()["x-frame-options"], "DENY");
    let csp = a.headers()["content-security-policy"].to_str().unwrap();
    assert!(
        csp.contains("connect-src 'self'") && !csp.contains("script-src 'unsafe"),
        "{csp}"
    );
}

#[tokio::test]
async fn signing_in_and_roles() {
    let dir = Folder::new("roles");
    let mut boss = Client::start(&dir).await;
    let again = json!({"company": "X", "name": "Thief", "password": "correct horse"});
    assert_eq!(
        boss.ask("/api/first", again).await.0,
        409,
        "only the first one becomes administrator"
    );
    boss.ok(
        "/api/people/add",
        json!({"name": "Clerk", "password": "blue bicycle"}),
    )
    .await;
    assert_eq!(
        boss.ask(
            "/api/people/add",
            json!({"name": "clerk", "password": "blue bicycle"})
        )
        .await
        .0,
        409
    );
    assert_eq!(
        boss.ask(
            "/api/people/add",
            json!({"name": "Shorty", "password": "short"})
        )
        .await
        .0,
        400
    );
    assert_eq!(
        boss.ask(
            "/api/people/change",
            json!({"name": "Boss", "admin": false})
        )
        .await
        .0,
        409,
        "one administrator stays"
    );

    let mut clerk = Client {
        app: boss.app.clone(),
        office: boss.office.clone(),
        cookie: String::new(),
    };
    assert_eq!(clerk.ask("/api/desk/status", json!({})).await.0, 401);
    assert_eq!(
        clerk
            .ask(
                "/api/login",
                json!({"name": "Clerk", "password": "wrong password"})
            )
            .await
            .0,
        400
    );
    clerk
        .ok(
            "/api/login",
            json!({"name": "CLERK", "password": "blue bicycle"}),
        )
        .await;
    assert_eq!(
        clerk.ok("/api/desk/status", json!({})).await["user"],
        json!({"name": "Clerk", "admin": false})
    );
    for (path, a) in [
        ("/api/people", json!({})),
        (
            "/api/people/add",
            json!({"name": "Friend", "password": "blue bicycle"}),
        ),
        (
            "/api/people/change",
            json!({"name": "Clerk", "admin": true}),
        ),
        ("/api/setup/info", json!({})),
        ("/api/setup/start", json!({})),
        ("/api/setup/quiet", json!({"from": "", "to": ""})),
        ("/api/setup/copy", json!({})),
        ("/api/setup/remove", json!({"name": "a.xlsx"})),
        (
            "/api/setup/database",
            json!({"kind": "sqlite", "place": "/etc"}),
        ),
        ("/api/desk/settings", json!({"late_days": 300})),
        ("/api/backup", json!({})),
    ] {
        assert_eq!(clerk.ask(path, a).await.0, 403, "{path}");
    }
    // Switched off: the open session ends at once.
    boss.ok(
        "/api/people/change",
        json!({"name": "Clerk", "active": false}),
    )
    .await;
    assert_eq!(clerk.ask("/api/desk/status", json!({})).await.0, 401);
    // Signed out: the old cookie is worth nothing.
    let old = boss.cookie.clone();
    boss.ok("/api/logout", json!({})).await;
    boss.cookie = old;
    assert_eq!(boss.ask("/api/desk/status", json!({})).await.0, 401);
}

#[tokio::test]
async fn guessing_passwords_is_slowed_down() {
    let dir = Folder::new("guess");
    let mut c = Client::start(&dir).await;
    for _ in 0..5 {
        assert_eq!(
            c.ask(
                "/api/login",
                json!({"name": "Boss", "password": "guess guess"})
            )
            .await
            .0,
            400
        );
    }
    assert_eq!(
        c.ask(
            "/api/login",
            json!({"name": "Boss", "password": "correct horse"})
        )
        .await
        .0,
        409
    );
}

#[tokio::test]
async fn one_company_never_sees_another() {
    let (a, b) = (Folder::new("one"), Folder::new("two"));
    let one = Client::start(&a).await;
    let mut two = Client::start(&b).await;
    assert_ne!(one.office.id, two.office.id);
    two.cookie = one.cookie.clone();
    assert_eq!(two.ask("/api/desk/status", json!({})).await.0, 401);
    // Even with the name of the cookie changed to the other company's.
    two.cookie = two.cookie.replace(&one.office.id, &two.office.id);
    assert_eq!(two.ask("/api/desk/status", json!({})).await.0, 401);
    assert!(
        Office::open(&a.0.join("company")).is_err(),
        "one app per folder"
    );
}

fn make_database(path: &std::path::Path) {
    let db = common::database();
    let c = rusqlite::Connection::open(path).unwrap();
    c.execute_batch("CREATE TABLE bills(id INTEGER PRIMARY KEY, bill_no TEXT, made_on DATE, party INTEGER, amount REAL, status TEXT);
        CREATE TABLE parties(code INTEGER PRIMARY KEY, title TEXT);").unwrap();
    for t in &db.tables {
        for i in 0..t.rows {
            let v: Vec<String> = t
                .columns
                .iter()
                .map(|c| match &c.cells[i] {
                    model::Value::Text(s) => s.to_string(),
                    model::Value::Date(d) => d.to_string(),
                    v => v.as_f64().unwrap().to_string(),
                })
                .collect();
            let marks = vec!["?"; v.len()].join(",");
            c.execute(
                &format!("INSERT INTO {} VALUES({marks})", t.name),
                rusqlite::params_from_iter(v),
            )
            .unwrap();
        }
    }
}

#[tokio::test]
async fn daily_rows_come_from_one_select_and_nothing_private_is_logged() {
    let dir = Folder::new("daily");
    let mut c = Client::start(&dir).await;
    let place = dir.0.join("shop.sqlite");
    make_database(&place);
    let d = c
        .ok(
            "/api/setup/database",
            json!({"kind": "sqlite", "place": place, "password": "hunter2hunter2"}),
        )
        .await;
    assert_eq!(d["ready"], true);
    assert!(!d.to_string().contains("hunter2"));
    for bad in ["mssql://sa:pw@host/db", "odbc:Driver=x", "/no/such/file"] {
        let (s, j) = c
            .ask(
                "/api/setup/database",
                json!({"kind": "sqlite", "place": bad}),
            )
            .await;
        assert_eq!(s, 400, "{j}");
    }
    // The finding is installed by hand here; the search itself has its own tests.
    let today = chrono::Local::now().date_naive();
    {
        let db = common::database();
        let region = common::region(&db);
        let mut tool = app::desk::local::Local {
            db: Arc::new(db),
            ..Default::default()
        };
        tool.regions.insert(common::REPORT.into(), Arc::new(region));
        let db = tool.db.clone();
        let mut desk = c.office.desk.lock().unwrap();
        desk.install(
            &mut tool,
            &common::boss(),
            common::at("2026-08-10"),
            &db,
            vec![common::finding()],
            app::desk::Come::Search,
            |_| {},
        )
        .unwrap();
    }
    let day = c
        .ok(
            "/api/desk/day",
            json!({"report": common::REPORT, "day": "2026-08-10"}),
        )
        .await;
    assert_eq!(day["rows"].as_array().unwrap().len(), 2, "{day}");
    assert_eq!(day["rows"][0]["cells"][1]["v"], "B-0121");
    assert_eq!(day["rows"][0]["cells"][2]["v"], "Bharat");
    let sql = std::fs::read_to_string(dir.0.join("company/queries.json")).unwrap();
    assert!(sql.contains("SELECT"));
    // A SELECT that does not give what the rule gives on a date of the old file is not used.
    c.office.side.lock().unwrap().rest_now();
    let con = rusqlite::Connection::open(&place).unwrap();
    con.execute("UPDATE bills SET made_on = made_on || ' 00:00:00'", [])
        .unwrap();
    std::fs::remove_file(dir.0.join("company/queries.json")).unwrap();
    let day = c
        .ok(
            "/api/desk/day",
            json!({"report": common::REPORT, "day": "2026-08-10"}),
        )
        .await;
    assert_eq!(day["rows"].as_array().unwrap().len(), 2, "{day}");

    // The secret: not in the store, not in a backup, readable by this user only.
    c.ok("/api/backup", json!({})).await;
    let mut files = vec![];
    for sub in ["company", "company/backups", "company/logs"] {
        files.extend(
            std::fs::read_dir(dir.0.join(sub))
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file()),
        );
    }
    assert!(
        files
            .iter()
            .any(|p| p.to_string_lossy().contains(&format!("company-{today}"))),
        "{files:?}"
    );
    for f in files {
        let bytes = std::fs::read(&f).unwrap();
        let has = |s: &str| bytes.windows(s.len()).any(|w| w == s.as_bytes());
        let secret = f.extension().is_some_and(|e| e == "secret");
        assert_eq!(has("hunter2"), secret, "{}", f.display());
        assert!(!has("correct horse"), "{}", f.display());
        if f.extension().is_some_and(|e| e == "log") {
            assert!(!has("Bharat") && !has("Boss") && !has("shop.sqlite") && has("/api/desk/day"));
        }
        #[cfg(unix)]
        if secret {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&f).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}

/// What `engine prove --out` would write for the made-up company.
fn written(id: &str, text: &str, by_people: bool) -> Vec<model::Finding> {
    use model::*;
    let mut f = common::finding();
    f.region = id.into();
    f.rowset = None;
    f.sql = Some(WrittenSql {
        text: text.into(),
        dialect: "sqlite".into(),
        day: Some("day".into()),
        key: vec!["BILL NO".into()],
        columns: [
            ("BILL NO", "BILL NO"),
            ("PARTY", "PARTY"),
            ("AMOUNT", "money"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .to_vec(),
        rows_by_people: by_people,
    });
    for x in &mut f.fields {
        x.source = match x.heading.as_str() {
            "DATE" => Source::Rule(Expr::Col {
                alias: "sql".into(),
                column: "DATE".into(),
            }),
            "BILL NO" | "PARTY" | "AMOUNT" => Source::Rule(Expr::Col {
                alias: WrittenSql::ALIAS.into(),
                column: x.heading.clone(),
            }),
            _ => Source::Typed {
                why: "no idea fitted".into(),
            },
        };
        x.score = Score {
            cells: 81,
            matched: 81,
            held_cells: 27,
            held_matched: 27,
            ..Score::default()
        };
        x.confidence = 0.96;
    }
    if let Some(w) = &mut f.sql {
        w.columns.insert(0, ("DATE".into(), "day".into()));
    }
    vec![f]
}
const BILLS: &str =
    "SELECT b.made_on AS day, b.bill_no AS \"BILL NO\", p.title AS \"PARTY\", b.amount AS money
    FROM bills b JOIN parties p ON p.code = b.party
    WHERE b.status <> 'X' AND b.made_on >= :from AND b.made_on <= :to";
impl Client {
    async fn definitions<T: serde::Serialize>(&mut self, f: &[T]) -> (u16, Json) {
        let r = self.request("/api/setup/definitions", serde_json::to_vec(f).unwrap());
        let (s, b) = self.send(r).await;
        let j: Json = serde_json::from_slice(&b).unwrap();
        if s != 200 {
            return (s.as_u16(), j);
        }
        for _ in 0..600 {
            let p = self.ok("/api/setup/progress", json!({})).await;
            if p["running"] == false {
                return (200, p);
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("the work never ends");
    }
    async fn on(&mut self, id: &str, method: &str, mut a: Json) -> Json {
        a["report"] = json!(id);
        self.ok(&format!("/api/desk/{method}"), a).await
    }
}
fn verdicts(proof: &Json) -> Vec<(String, String)> {
    let word = |c: &Json, k: &str| c[k].as_str().unwrap().to_string();
    let all = proof["columns"].as_array().unwrap();
    all.iter()
        .map(|c| (word(c, "verdict"), word(c, "used")))
        .collect()
}

#[tokio::test]
async fn a_written_select_fills_the_report_and_is_proven_again_here() {
    let dir = Folder::new("written");
    let mut c = Client::start(&dir).await;
    let book = common::old_workbook(&common::region(&common::database()));
    let id = &book::regions(&[book::read("Bills.xlsx", &book)])[0]
        .id
        .clone();
    assert_eq!(
        c.definitions(&written(id, BILLS, false)).await.0,
        400,
        "no workbook yet"
    );
    let r = c.request("/api/setup/upload?name=Bills.xlsx", book);
    assert_eq!(c.send(r).await.0, 200);
    assert_eq!(
        c.definitions(&written(id, BILLS, false)).await.0,
        400,
        "no database yet"
    );
    let place = dir.0.join("shop.sqlite");
    make_database(&place);
    let db = json!({"kind": "sqlite", "place": place});
    c.ok("/api/setup/database", db).await;

    // People choose the rows: the key is typed, the rest is looked up.
    let (s, p) = c.definitions(&written(id, BILLS, true)).await;
    assert_eq!((s, &p["error"]), (200, &Json::Null), "{p}");
    let on = json!({"day": "2026-08-10"});
    let d = c.on(id, "day", on.clone()).await;
    assert_eq!(d["rows"].as_array().unwrap().len(), 0, "{d}");
    assert_eq!(d["looked_up_by"], json!(["BILL NO"]));
    let day = chrono::NaiveDate::from_ymd_opt(2026, 8, 10).unwrap();
    let why = json!({"day": day, "reason": "test"});
    c.on(id, "add_row", why.clone()).await;
    let mut a = why.clone();
    a["values"] = json!([{"row": "hand-1", "heading": "BILL NO", "text": "b-0121 "}]);
    let d = c.on(id, "save", a).await;
    assert_eq!(d["rows"][0]["cells"][2]["v"], "Bharat", "{d}");
    assert_eq!(d["rows"][0]["cells"][2]["open"], Json::Null, "{d}");
    assert_eq!(d["rows"][0]["cells"][3]["v"], 896.25, "{d}");
    // A key the database does not have: people type the rest themselves.
    c.on(id, "add_row", why.clone()).await;
    let mut a = why.clone();
    a["values"] = json!([{"row": "hand-2", "heading": "BILL NO", "text": "B-7777"}]);
    let d = c.on(id, "save", a).await;
    assert_eq!(d["rows"][1]["cells"][2]["v"], Json::Null, "{d}");

    // The SELECT gives the rows.
    let (s, p) = c.definitions(&written(id, BILLS, false)).await;
    assert_eq!((s, &p["error"]), (200, &Json::Null), "{p}");
    let proof = c.on(id, "proof", json!({})).await;
    assert_eq!(proof["trouble"], Json::Null, "{proof}");
    assert_eq!(proof["rowset"]["verdict"], "proved");
    assert_eq!(proof["rowset"]["score"]["rows_found"], 108);
    let v = verdicts(&proof);
    assert!(
        v[..4].iter().all(|x| x == &("proved".into(), "db".into())),
        "{v:?}"
    );
    assert_eq!(v[4], ("typed".into(), "typed".into()));
    let col = c.on(id, "column", json!({"heading": "AMOUNT"})).await;
    assert_eq!(col["checked"]["exceptions"].as_array().unwrap().len(), 1);
    assert_eq!(col["rule"], "Column \"money\" of the SELECT");
    let d = c.on(id, "day", json!({"day": "2026-08-11"})).await;
    assert_eq!(d["rows"].as_array().unwrap().len(), 3, "{d}");
    assert_eq!(d["rows"][0]["cells"][0]["v"], json!({"d": "2026-08-11"}));
    assert_eq!(d["rows"][0]["cells"][1]["v"], "B-0124");
    // A rule of the finder cannot be mixed into it.
    let mix = json!({"heading": "PARTY", "action": "correct", "kind": "rule", "rule": "row.party"});
    let mut a = mix.clone();
    a["report"] = json!(id);
    assert_eq!(c.ask("/api/desk/decide", a).await.0, 400);
    c.on(
        id,
        "decide",
        json!({"heading": "PARTY", "action": "reject"}),
    )
    .await;
    let v = verdicts(&c.on(id, "proof", json!({})).await);
    assert_eq!(v[2], ("proved".into(), "typed".into()));

    // The same claims with a SELECT that does worse on this database: nothing may look certain.
    let wrong = BILLS.replace("b.amount AS", "b.amount + b.id % 2 AS");
    let (_, p) = c.definitions(&written(id, &wrong, false)).await;
    assert_eq!(p["error"], Json::Null, "{p}");
    let v = verdicts(&c.on(id, "proof", json!({})).await);
    assert_eq!(v[3], ("check".into(), "waiting".into()));
    assert_eq!(
        v[2],
        ("proved".into(), "db".into()),
        "an old no was about the old SELECT"
    );
    for (sql, by) in [
        ("DELETE FROM bills", false),
        ("SELECT 1 AS x", true),
        ("SELECT 1 AS x", false),
    ] {
        let (_, p) = c.definitions(&written(id, sql, by)).await;
        assert_eq!(p["error"], Json::Null, "{p}");
        let proof = c.on(id, "proof", json!({})).await;
        assert!(proof["trouble"].is_string(), "{proof}");
        assert!(
            verdicts(&proof)[..4]
                .iter()
                .all(|x| x.1 == "waiting" && x.0 == "check"),
            "{proof}"
        );
    }
    let con = rusqlite::Connection::open(&place).unwrap();
    let n: i64 = con
        .query_row("SELECT count(*) FROM bills", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 150);
    let mut other = written(id, BILLS, false);
    other[0].sql.as_mut().unwrap().dialect = "postgres".into();
    c.definitions(&other).await;
    let proof = c.on(id, "proof", json!({})).await;
    assert!(
        proof["trouble"].as_str().unwrap().contains("postgres"),
        "{proof}"
    );
}

/// A company with its workbook and database, before any definition.
async fn with_books(dir: &Folder) -> (Client, String) {
    let mut c = Client::start(dir).await;
    let book = common::old_workbook(&common::region(&common::database()));
    let id = (book::regions(&[book::read("Bills.xlsx", &book)])[0].id).clone();
    let r = c.request("/api/setup/upload?name=Bills.xlsx", book);
    assert_eq!(c.send(r).await.0, 200);
    let place = dir.0.join("shop.sqlite");
    make_database(&place);
    let db = json!({"kind": "sqlite", "place": place});
    c.ok("/api/setup/database", db).await;
    (c, id)
}
/// The same company when the app is started again.
async fn again(dir: &Folder) -> Client {
    let mut c = Client::new(dir);
    let a = json!({"name": "Boss", "password": "correct horse"});
    c.ok("/api/login", a).await;
    c
}
fn proven(id: &str, doubts: &[(Option<&str>, &[&str])]) -> app::desk::doubt::Proven {
    let doubts = doubts.iter().map(|(h, values)| app::desk::doubt::Doubt {
        heading: h.map(Into::into),
        by: "PARTY".into(),
        values: values.iter().map(model::Value::text).collect(),
        from: Some(common::day("2026-08-01")),
        text: "ask the client".into(),
    });
    let mut finding = written(id, BILLS, false).remove(0);
    let doubts: Vec<_> = doubts.collect();
    for d in &doubts {
        for f in &mut finding.fields {
            // as `prove` does: below what is used without a yes
            if d.heading.as_ref() == Some(&f.heading) {
                f.confidence = 0.85;
            }
        }
    }
    app::desk::doubt::Proven {
        finding,
        doubts,
        waiting: None,
    }
}
fn wrong(at: &str, heading: &str, kind: model::MistakeKind) -> model::Mistake {
    model::Mistake {
        at: at.into(),
        heading: heading.into(),
        in_book: model::Value::Null,
        expected: model::Value::Null,
        kind,
        explain: "made up".into(),
        confidence: 0.8,
    }
}
fn cells(d: &Json, column: usize) -> Vec<Json> {
    let rows = d["rows"].as_array().unwrap();
    rows.iter()
        .map(|r| r["cells"][column]["v"].clone())
        .collect()
}

/// `prove` and the app have this file in common, and nothing else.
#[test]
fn the_file_of_prove_is_understood() {
    let of = |m: &str| Some(m.to_string());
    let f = written("a", BILLS, false).remove(0);
    let mut bare = f.clone();
    bare.sql = None;
    let theirs = prove::prove::Proven {
        finding: bare,
        doubts: vec![prove::prove::Doubt {
            heading: of("AMOUNT"),
            by: "PARTY".into(),
            values: vec![model::Value::Int(4), model::Value::text("Esha")],
            from: Some(common::day("2026-08-01")),
            text: "a question".into(),
        }],
        waiting: Some(Box::new(f)),
    };
    let ours: app::desk::doubt::Proven =
        serde_json::from_slice(&serde_json::to_vec(&theirs).unwrap()).unwrap();
    assert_eq!(json!(ours), json!(theirs));
    let ours = app::desk::doubt::Found::from(ours);
    assert!(ours.waits && ours.finding.sql.is_some());
    assert_eq!(ours.doubts[0].values.len(), 2);
}

#[tokio::test]
async fn a_question_about_the_rows_stays_until_it_is_answered() {
    let dir = Folder::new("doubt-rows");
    let (mut c, id) = with_books(&dir).await;
    let id = id.as_str();
    // Esha and Farid have bills on 11/08, Gita too
    let file = [proven(id, &[(None, &["ESHA", "Farid"])])];
    let (s, p) = c.definitions(&file).await;
    assert_eq!((s, &p["error"]), (200, &Json::Null), "{p}");
    let status = c.ok("/api/desk/status", json!({})).await;
    let q = &status["reports"][0]["questions"][0];
    assert_eq!(q["state"], "open", "{status}");
    let say = "For PARTY “ESHA” and “Farid”, the old workbook and the database do not have the same rows since 01/08/2026.";
    assert_eq!(q["say"], say);
    let q = c.on(id, "proof", json!({})).await["questions"][0].clone();
    let on = json!({"day": "2026-08-11"});
    let d = c.on(id, "day", on.clone()).await;
    assert_eq!(cells(&d, 2), ["Esha", "Farid", "Gita"], "{d}");
    let marked = [d["rows"][0]["key"].clone(), d["rows"][1]["key"].clone()];
    assert_eq!(d["asked"][0]["rows"], json!(marked), "{d}");

    // No workbook without a clear yes, and "go on with blanks" is not one.
    let mut a = json!({"report": id, "day": "2026-08-11", "anyway": true});
    let (s, no) = c.ask("/api/desk/generate", a.clone()).await;
    assert_eq!((s, &no["questions"][0]["say"]), (422, &json!(say)), "{no}");
    assert_eq!(no["questions"][0]["rows"].as_array().unwrap().len(), 2);
    // A day without rows of these codes asks as well: one can be missing.
    let other = json!({"report": id, "day": "2026-08-14", "anyway": true});
    let d = c.on(id, "day", other.clone()).await;
    let none = !cells(&d, 2).iter().any(|v| v == "Esha" || v == "Farid");
    let (s, no) = c.ask("/api/desk/generate", other).await;
    assert_eq!(s, 422);
    if none {
        assert!(no.to_string().contains("Is one missing?"), "{no}");
    }
    a["looked"] = json!(true);
    let r = c.request("/api/desk/generate", a.to_string());
    assert_eq!(c.send(r).await.0, 200);
    let kept = c.on(id, "history", json!({})).await["events"][0]["detail"].clone();
    assert_eq!(kept["questions"][0]["question"], say, "{kept}");
    assert_eq!(kept["questions"][0]["state"], "open");

    // Only an administrator answers, with a reason; "later" makes the workbook and repeats the question.
    let answer = |says: Json, note: &str| json!({"report": id, "doubt": q["id"], "says": says, "note": note});
    let (s, no) = c
        .ask("/api/desk/settle", answer(json!("database"), " "))
        .await;
    assert_eq!(s, 400, "{no}");
    c.ok("/api/desk/settle", answer(json!("later"), "")).await;
    drop(c);
    let mut c = again(&dir).await;
    let mut a = json!({"report": id, "day": "2026-08-12", "anyway": true});
    let r = c.request("/api/desk/generate", a.to_string());
    let (s, _) = c.send(r).await;
    assert_eq!(s, 200);
    let kept = c.on(id, "history", json!({})).await["events"][0]["detail"].clone();
    assert_eq!(kept["questions"][0]["state"], "later", "{kept}");

    // "The workbook is right": these rows are not used, a person adds them, and is reminded when none is there.
    c.ok("/api/desk/settle", answer(json!("book"), "Ravi, by phone"))
        .await;
    drop(c);
    let mut c = again(&dir).await;
    let on = json!({"day": "2026-08-13"});
    let d = c.on(id, "day", on.clone()).await;
    let theirs: Vec<bool> = (cells(&d, 2).iter())
        .map(|v| v == "Esha" || v == "Farid")
        .collect();
    let aside: Vec<bool> = (d["rows"].as_array().unwrap().iter())
        .map(|r| r["aside"] == true)
        .collect();
    assert!(theirs.contains(&true) && theirs.contains(&false), "{d}");
    assert_eq!(theirs, aside, "{d}");
    // a date whose workbook is made stays as it is
    let made = c.on(id, "day", json!({"day": "2026-08-11"})).await;
    assert!(
        made["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["aside"] == false),
        "{made}"
    );
    a["day"] = json!("2026-08-13");
    let (s, no) = c.ask("/api/desk/generate", a.clone()).await;
    assert!(
        s == 422 && no.to_string().contains("none is there yet"),
        "{no}"
    );
    let aside_row = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["aside"] == true)
        .unwrap();
    let back = json!({"report": id, "day": "2026-08-13", "row": aside_row["key"], "back": true, "reason": "x"});
    assert_eq!(c.ask("/api/desk/leave_out", back).await.0, 409);
    c.on(id, "add_row", json!({"day": "2026-08-13", "reason": "x"}))
        .await;
    let v = json!([{"row": "hand-1", "heading": "PARTY", "text": "Esha"}]);
    c.on(
        id,
        "save",
        json!({"day": "2026-08-13", "reason": "x", "values": v}),
    )
    .await;
    let r = c.request("/api/desk/generate", a.to_string());
    assert_eq!(c.send(r).await.0, 200);

    // Loaded again with the same question the answer stays; with one more code it is asked anew.
    c.definitions(&[proven(id, &[(None, &["Farid"])])]).await;
    let p = c.on(id, "proof", json!({})).await;
    assert_eq!(p["questions"][0]["state"], "book", "{p}");
    c.definitions(&[proven(id, &[(None, &["Farid", "Gita"])])])
        .await;
    let p = c.on(id, "proof", json!({})).await;
    assert_eq!(
        (
            p["questions"].as_array().unwrap().len(),
            &p["questions"][0]["state"]
        ),
        (1, &json!("open")),
        "{p}"
    );
    // A later file without the question: nothing is asked, marked or held back.
    c.definitions(&[proven(id, &[])]).await;
    drop(c);
    let mut c = again(&dir).await;
    let p = c.on(id, "proof", json!({})).await;
    assert_eq!(p["questions"], json!([]));
    let d = c.on(id, "day", json!({"day": "2026-08-14"})).await;
    assert_eq!(d["asked"], json!([]), "{d}");
    a["day"] = json!("2026-08-14");
    let r = c.request("/api/desk/generate", a.to_string());
    assert_eq!(c.send(r).await.0, 200);
}

#[tokio::test]
async fn a_question_about_a_column_is_answered_for_its_rows_only() {
    let dir = Folder::new("doubt-column");
    let (mut c, id) = with_books(&dir).await;
    let id = id.as_str();
    let mut file = [proven(id, &[(Some("AMOUNT"), &["Esha"])])];
    file[0].doubts[0].from = Some(common::day("2026-08-11"));
    let (_, p) = c.definitions(&file).await;
    assert_eq!(p["error"], Json::Null, "{p}");
    let on = json!({"day": "2026-08-11"});
    let amounts = |d: &Json| {
        let mut all: Vec<(String, bool, bool)> = vec![];
        for r in d["rows"].as_array().unwrap() {
            let c = &r["cells"][3];
            let who = r["cells"][2]["v"].as_str().unwrap().to_string();
            all.push((who, c["v"].is_number(), c["open"] == true));
        }
        all.sort();
        all
    };
    let x = |a: &str, b, c| (a.to_string(), b, c);
    // Nobody has answered: people type the column, and the row in question is marked.
    let d = c.on(id, "day", on.clone()).await;
    let typed = [
        x("Esha", false, true),
        x("Farid", false, true),
        x("Gita", false, true),
    ];
    assert_eq!(amounts(&d), typed, "{d}");
    assert_eq!(d["asked"][0]["rows"].as_array().unwrap().len(), 1, "{d}");
    let q = c.on(id, "proof", json!({})).await["questions"][0].clone();
    let answer = |says: &str| json!({"report": id, "doubt": q["id"], "says": says, "note": "Ravi"});
    // The workbook is right: the others come from the database, this one is typed beside what it says.
    let p = c.ok("/api/desk/settle", answer("book")).await;
    assert_eq!(p["columns"][3]["used"], "db", "{p}");
    let d = c.on(id, "day", on.clone()).await;
    let one = [
        x("Esha", false, true),
        x("Farid", true, false),
        x("Gita", true, false),
    ];
    assert_eq!(amounts(&d), one, "{d}");
    let rows = d["rows"].as_array().unwrap();
    let esha = rows.iter().find(|r| r["cells"][2]["v"] == "Esha").unwrap();
    assert!(esha["cells"][3]["db"].is_number(), "{esha}");
    let v = json!([{"row": esha["key"], "heading": "AMOUNT", "text": "12.5"}]);
    let d = c
        .on(
            id,
            "save",
            json!({"day": "2026-08-11", "reason": "x", "values": v}),
        )
        .await;
    assert_eq!(d["rows"][0]["cells"][3]["v"], 12.5, "{d}");
    // Before the day it begins the database is right.
    let d = c.on(id, "day", json!({"day": "2026-08-10"})).await;
    assert_eq!(d["asked"], json!([]), "{d}");
    assert!(
        cells(&d, 2).contains(&json!("Bharat")) && amounts(&d).iter().all(|x| x.1),
        "{d}"
    );
    drop(c);
    let mut c = again(&dir).await;
    let p = c.ok("/api/desk/settle", answer("database")).await;
    assert_eq!(p["columns"][3]["used"], "db");
    // Taken back, everything is as before it.
    let mut undo = answer("later");
    undo["says"] = Json::Null;
    let p = c.ok("/api/desk/settle", undo.clone()).await;
    assert_eq!(
        (&p["columns"][3]["used"], &p["questions"][0]["state"]),
        (&json!("waiting"), &json!("open")),
        "{p}"
    );
    assert_eq!(c.ask("/api/desk/settle", undo).await.0, 409);
    // The yes that came with an answer goes with the question.
    c.ok("/api/desk/settle", answer("database")).await;
    c.definitions(&[proven(id, &[])]).await;
    let p = c.on(id, "proof", json!({})).await;
    assert_eq!(
        (
            &p["columns"][3]["used"],
            &p["columns"][3]["decision"],
            &p["questions"]
        ),
        (&json!("db"), &Json::Null, &json!([])),
        "{p}"
    );
}

#[tokio::test]
async fn rows_that_wait_are_used_after_a_yes_with_a_reason() {
    let dir = Folder::new("rows-wait");
    let (mut c, id) = with_books(&dir).await;
    let id = id.as_str();
    // The SELECT also gives the cancelled bills, which the workbook does not have.
    let all = BILLS.replace("b.status <> 'X' AND ", "");
    let mut later = written(id, &all, false).remove(0);
    let mut f = later.clone();
    f.sql = None;
    for x in &mut f.fields {
        x.source = model::Source::Unsure {
            best: None,
            why: "waits".into(),
        };
    }
    later.mistakes = vec![wrong("", "BILL NO", model::MistakeKind::MissingRow)];
    let file = app::desk::doubt::Proven {
        finding: f,
        doubts: proven(id, &[(None, &["Esha"])]).doubts,
        waiting: Some(Box::new(later)),
    };
    let (_, p) = c.definitions(std::slice::from_ref(&file)).await;
    assert_eq!(p["error"], Json::Null, "{p}");
    let status = c.ok("/api/desk/status", json!({})).await;
    let say = status["reports"][0]["rows_wait"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(say.contains("sure yet: 12 rows of the database"), "{say}");
    let p = c.on(id, "proof", json!({})).await;
    assert_eq!(p["rowset"]["used"], false);
    assert_eq!(
        p["rowset"]["only_in_db"].as_array().unwrap().len(),
        12,
        "{p}"
    );
    assert!(verdicts(&p).iter().all(|x| x.1 != "db"), "{p}");
    // Nothing is used, and nothing is asked in the daily work either.
    let on = json!({"day": "2026-08-11"});
    let d = c.on(id, "day", on.clone()).await;
    assert_eq!((&d["rows"], &d["asked"]), (&json!([]), &json!([])), "{d}");

    // A row the database has more is no mistake of the workbook while nobody has said that it belongs there.
    let m = c.ok("/api/desk/mistakes", json!({})).await;
    assert_eq!((&m["mistakes"], &m["held"]), (&json!([]), &json!(1)));

    let mut yes = json!({"report": id, "heading": "", "action": "accept"});
    assert_eq!(
        c.ask("/api/desk/decide", yes.clone()).await.0,
        400,
        "no reason"
    );
    yes["note"] = json!("Ravi: cancelled ones belong in it");
    c.ok("/api/desk/decide", yes).await;
    drop(c);
    let mut c = again(&dir).await;
    let kept = c.on(id, "history", json!({})).await["events"][0].clone();
    assert_eq!(
        (&kept["by"], &kept["detail"]["reason"]),
        (&json!("Boss"), &json!("Ravi: cancelled ones belong in it")),
        "{kept}"
    );
    let p = c.on(id, "proof", json!({})).await;
    assert_eq!(
        (&p["rows_wait"], &p["rowset"]["used"]),
        (&Json::Null, &json!(true))
    );
    assert!(verdicts(&p)[..4].iter().all(|x| x.1 == "db"), "{p}");
    let m = c.ok("/api/desk/mistakes", json!({})).await;
    assert_eq!(
        (m["mistakes"].as_array().unwrap().len(), &m["held"]),
        (1, &json!(0))
    );
    let d = c.on(id, "day", on.clone()).await;
    assert_eq!(d["rows"].as_array().unwrap().len(), 3, "{d}");
    assert_eq!(d["asked"].as_array().unwrap().len(), 1, "{d}");
    // Loaded again, the yes stays with the same SELECT and goes with another one.
    c.definitions(std::slice::from_ref(&file)).await;
    assert_eq!(
        c.on(id, "day", on.clone()).await["rows"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let mut other = file.clone();
    let sql = other.waiting.as_mut().unwrap().sql.as_mut().unwrap();
    sql.text = format!("{} ", sql.text);
    c.definitions(&[other]).await;
    assert_eq!(c.on(id, "day", on).await["rows"], json!([]));
}

#[tokio::test]
async fn a_cell_in_question_is_no_mistake_until_the_database_is_right() {
    let dir = Folder::new("doubt-mistake");
    let (mut c, id) = with_books(&dir).await;
    let id = id.as_str();
    let book = common::old_workbook(&common::region(&common::database()));
    let r = &book::regions(&[book::read("Bills.xlsx", &book)])[0];
    let of = |who: &str| {
        let who = model::Value::text(who);
        let row = r.rows.iter().find(|x| x.cells[2].value == who).unwrap();
        wrong(&row.cells[3].at, "AMOUNT", model::MistakeKind::Typo)
    };
    let mut file = proven(id, &[(Some("AMOUNT"), &["Esha"])]);
    file.doubts[0].from = None;
    file.finding.mistakes = vec![of("Esha"), of("Farid")];
    c.definitions(&[file]).await;
    let m = c.ok("/api/desk/mistakes", json!({})).await;
    assert_eq!(
        (m["mistakes"].as_array().unwrap().len(), &m["held"]),
        (1, &json!(1)),
        "{m}"
    );
    let q = c.on(id, "proof", json!({})).await["questions"][0]["id"].clone();
    let mut a = json!({"report": id, "doubt": q, "says": "book", "note": "Ravi"});
    c.ok("/api/desk/settle", a.clone()).await;
    assert_eq!(c.ok("/api/desk/mistakes", json!({})).await["held"], 1);
    a["says"] = json!("database");
    c.ok("/api/desk/settle", a).await;
    assert_eq!(c.ok("/api/desk/mistakes", json!({})).await["held"], 0);
}

/// From some day on staff write other words: nothing is written until an administrator accepts the table.
#[tokio::test]
async fn new_words_are_written_only_after_a_person_accepts_them() {
    use model::*;
    let dir = Folder::new("words");
    let mut c = Client::start(&dir).await;
    let book = common::old_workbook(&common::region(&common::database()));
    let id = &book::regions(&[book::read("Bills.xlsx", &book)])[0]
        .id
        .clone();
    let r = c.request("/api/setup/upload?name=Bills.xlsx", book);
    assert_eq!(c.send(r).await.0, 200);
    let place = dir.0.join("shop.sqlite");
    make_database(&place);
    let db = json!({"kind": "sqlite", "place": place});
    c.ok("/api/setup/database", db).await;

    let mut f = written(id, BILLS, false);
    let party = f[0].fields.iter_mut().find(|x| x.heading == "PARTY");
    let party = party.unwrap();
    let col = Expr::Col {
        alias: WrittenSql::ALIAS.into(),
        column: "PARTY".into(),
    };
    party.source = Source::Unsure {
        best: Some(Expr::Case {
            when: vec![(
                Pred::Cmp {
                    left: Box::new(Expr::ReportDate),
                    op: Op::Ge,
                    right: Box::new(Expr::Const(Value::Date(common::day("2026-08-11")))),
                },
                Expr::Map {
                    of: Box::new(col.clone()),
                    pairs: [" esha", "Farid"]
                        .map(|a| (Value::text(a), Value::text(format!("New {}", a.trim()))))
                        .to_vec(),
                    otherwise: Some(Box::new(col.clone())),
                },
            )],
            otherwise: Box::new(col),
        }),
        why: "The workbook writes other words from 11/08/2026 on.".into(),
    };
    party.confidence = 0.5;
    let (s, p) = c.definitions(&f).await;
    assert_eq!((s, &p["error"]), (200, &Json::Null), "{p}");
    let old = json!({"day": "2026-08-10"});
    let new = json!({"day": "2026-08-11"});
    let words = |d: &Json| -> Vec<Json> {
        let rows = d["rows"].as_array().unwrap();
        rows.iter().map(|r| r["cells"][2]["v"].clone()).collect()
    };
    let what = json!({"heading": "PARTY"});
    let col = c.on(id, "column", what.clone()).await;
    assert_eq!(
        (&col["verdict"], &col["used"]),
        (&json!("unsure"), &json!("waiting")),
        "{col}"
    );
    let rule = col["rule"].as_str().unwrap();
    assert!(
        rule.contains("from 11/08/2026 on:") && rule.contains("esha -> New esha"),
        "{rule}"
    );
    // the old file is from before that day, so the whole rule agrees with it
    assert_eq!(col["checked"]["exceptions"], json!([]), "{col}");
    assert_ne!(col["checked"]["cells"], 0);
    for day in [&old, &new] {
        let d = c.on(id, "day", day.clone()).await;
        assert!(
            !words(&d).is_empty() && words(&d).iter().all(Json::is_null),
            "{d}"
        );
    }
    let mut a = what.clone();
    a["action"] = json!("accept");
    c.on(id, "decide", a).await;
    assert_eq!(c.on(id, "column", what).await["used"], "db");
    let begins = |v: &Json| v.as_str().unwrap().starts_with("New ");
    let d = c.on(id, "day", old).await;
    assert!(!words(&d).iter().any(begins), "{d}");
    let d = c.on(id, "day", new).await;
    let mut got: Vec<_> = words(&d).iter().map(|v| v.to_string()).collect();
    got.sort_unstable();
    // a value that is not in the table stays as it is
    assert_eq!(got, ["\"Gita\"", "\"New Farid\"", "\"New esha\""], "{d}");
}
#[tokio::test]
async fn hours_to_leave_the_server_alone() {
    let dir = Folder::new("quiet");
    let mut c = Client::start(&dir).await;
    let info = c.ok("/api/setup/info", json!({})).await;
    assert_eq!((&info["quiet"], &info["copy"]), (&Json::Null, &Json::Null));
    assert_eq!(c.ask("/api/setup/copy", json!({})).await.0, 409);
    for bad in [
        json!({"from": "9", "to": "12:00"}),
        json!({"from": "09:00", "to": ""}),
    ] {
        let (code, e) = c.ask("/api/setup/quiet", bad).await;
        assert_eq!(code, 400, "{e}");
    }
    let to = json!({"from": "09:00", "to": "12:00"});
    let info = c.ok("/api/setup/quiet", to.clone()).await;
    assert_eq!(info["quiet"]["from"], "09:00:00", "{info}");
    let info = c
        .ok("/api/setup/quiet", json!({"from": "", "to": ""}))
        .await;
    assert_eq!(info["quiet"], Json::Null);
}
#[tokio::test]
async fn files_that_are_not_workbooks_are_refused() {
    let dir = Folder::new("upload");
    let mut c = Client::start(&dir).await;
    for (name, body) in [
        ("..%2F..%2Fx.db", "x"),
        (".xlsx", "x"),
        ("a.exe", "MZ"),
        ("a.xlsx", "not a zip"),
    ] {
        let r = c.request(&format!("/api/setup/upload?name={name}"), body);
        let (s, b) = c.send(r).await;
        assert_eq!(s, 400, "{name}: {}", String::from_utf8_lossy(&b));
    }
    assert_eq!(
        std::fs::read_dir(dir.0.join("company/books"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn history_cannot_be_changed_even_in_the_file() {
    let dir = Folder::new("history");
    let o = Office::open(&dir.0.join("company")).unwrap();
    let desk = o.desk.lock().unwrap();
    desk.store.db.execute("INSERT INTO events(at, by, kind, detail) VALUES('2026-01-01T00:00:00Z', 'a', 'save', '{}')", []).unwrap();
    assert!(desk
        .store
        .db
        .execute("UPDATE events SET by = 'b'", [])
        .is_err());
    assert!(desk.store.db.execute("DELETE FROM events", []).is_err());
}
