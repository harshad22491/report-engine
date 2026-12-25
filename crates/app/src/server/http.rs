//! The app on 127.0.0.1. Every request is checked for where it comes from before anything else.
use super::office::{held, now, Office};
use crate::desk::store::{Op, Store};
use crate::desk::{admin, log, Actor, Answer, Refusal, Reply};
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json as Body2, Router};
use serde::Deserialize;
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

const PAGE: &str = include_str!(concat!(env!("OUT_DIR"), "/app.html"));
#[derive(Clone)]
pub struct App {
    pub office: Arc<Office>,
    pub port: u16,
}

pub fn router(app: App) -> Router {
    Router::new()
        .route("/", get(page))
        .route("/api/health", get(health))
        .route("/api/session", post(session))
        .route("/api/first", post(first))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/password", post(password))
        .route("/api/people", post(people))
        .route("/api/people/add", post(add_person))
        .route("/api/people/change", post(change_person))
        .route("/api/backup", post(backup))
        .route("/api/setup/{what}", post(setup))
        .route(
            "/api/setup/upload",
            post(upload).layer(DefaultBodyLimit::max(101 << 20)),
        )
        .route(
            "/api/setup/definitions",
            post(definitions).layer(DefaultBodyLimit::max(101 << 20)),
        )
        .route("/api/desk/{method}", post(desk))
        .fallback(|| async { StatusCode::NOT_FOUND })
        .layer(middleware::from_fn_with_state(app.clone(), gate))
        .with_state(app)
}

/// Only pages served by this app, on this computer, may ask; and every answer says how it may be used.
async fn gate(State(app): State<App>, r: Request, next: Next) -> Response {
    let t = Instant::now();
    let h = r.headers();
    let ours = [
        format!("127.0.0.1:{}", app.port),
        format!("localhost:{}", app.port),
    ];
    let text = |n: header::HeaderName| h.get(n).and_then(|v| v.to_str().ok());
    let host = text(header::HOST).is_some_and(|x| ours.iter().any(|o| o == x));
    let origin = match h.get(header::ORIGIN) {
        None => true,
        Some(o) => o
            .to_str()
            .is_ok_and(|o| ours.iter().any(|x| o == format!("http://{x}"))),
    };
    let site = h
        .get("sec-fetch-site")
        .is_none_or(|v| v == "same-origin" || v == "none");
    let marked = r.method() == Method::GET || h.contains_key("x-requested-by");
    let path = r.uri().path().to_string();
    let mut out = if host && origin && site && marked {
        next.run(r).await
    } else {
        let e = json!({"error": "This request does not come from the app's own page."});
        (StatusCode::FORBIDDEN, Body2(e)).into_response()
    };
    let h = out.headers_mut();
    for (k, v) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        ("cross-origin-opener-policy", "same-origin"),
        ("cross-origin-resource-policy", "same-origin"),
        ("cache-control", "no-store"),
    ] {
        h.insert(k, HeaderValue::from_static(v));
    }
    if path.starts_with("/api/") && path != "/api/setup/progress" && path != "/api/health" {
        let known = if out.status() == StatusCode::NOT_FOUND {
            "/api/?"
        } else {
            &path
        };
        app.office
            .log
            .line(known, out.status().as_u16(), t.elapsed().as_millis());
    }
    out
}
fn refuse(r: Refusal) -> Response {
    let s = StatusCode::from_u16(r.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (s, Body2(r.json())).into_response()
}
fn answer(r: Answer<Json>) -> Response {
    match r {
        Ok(j) => Body2(j).into_response(),
        Err(e) => refuse(e),
    }
}
/// The store and the database block; they get a thread of their own.
async fn work<T: Send + 'static>(f: impl FnOnce() -> Answer<T> + Send + 'static) -> Answer<T> {
    tokio::task::spawn_blocking(f).await.unwrap_or_else(|_| {
        Err(Refusal::Broken(
            "The app met a fault and did not finish this. Nothing was saved.".into(),
        ))
    })
}
async fn page() -> Response {
    // The build writes the hash of the page's one script into it.
    let hash = PAGE
        .split_once("<!--script:")
        .and_then(|x| x.1.split_once("-->"))
        .map_or("", |x| x.0);
    let csp = format!("default-src 'none'; script-src '{hash}'; style-src 'unsafe-inline'; img-src data:; connect-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'");
    let mut r = Html(PAGE).into_response();
    if let Ok(v) = HeaderValue::from_str(&csp) {
        r.headers_mut().insert(header::CONTENT_SECURITY_POLICY, v);
    }
    r
}
async fn health() -> Response {
    Body2(json!({"status": "ok", "version": env!("CARGO_PKG_VERSION")})).into_response()
}

// ------------------------------------------------------------ who is here
fn cookie_name(o: &Office) -> String {
    format!("report-engine-{}", o.id)
}
fn token(o: &Office, h: &HeaderMap) -> Option<String> {
    let name = cookie_name(o);
    h.get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|p| p.trim().split_once('='))
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v.to_string())
}
fn set_cookie(o: &Office, token: Option<&str>) -> HeaderValue {
    let age = if token.is_some() { 7 * 24 * 3600 } else { 0 };
    let s = format!(
        "{}={}; Path=/; HttpOnly; SameSite=Strict; Max-Age={age}",
        cookie_name(o),
        token.unwrap_or("")
    );
    HeaderValue::from_str(&s).unwrap_or(HeaderValue::from_static(""))
}
fn actor(o: &Office, h: &HeaderMap) -> Answer<Option<Actor>> {
    match token(o, h) {
        Some(t) => held(&o.desk).store.session(&t, now().at),
        None => Ok(None),
    }
}
/// Run for a signed-in person, else 401.
async fn signed<T: Send + 'static>(
    app: App,
    h: HeaderMap,
    f: impl FnOnce(&Arc<Office>, &Actor) -> Answer<T> + Send + 'static,
    show: impl FnOnce(T) -> Response,
) -> Response {
    let o = app.office.clone();
    let done = work(move || match actor(&o, &h)? {
        Some(who) => f(&o, &who).map(Some),
        None => Ok(None),
    });
    match done.await {
        Ok(Some(x)) => show(x),
        Ok(None) => {
            let e = json!({"error": "Please sign in again. What you typed is lost only if you close this page."});
            (StatusCode::UNAUTHORIZED, Body2(e)).into_response()
        }
        Err(e) => refuse(e),
    }
}
fn shown(j: Json) -> Response {
    Body2(j).into_response()
}
async fn session(State(app): State<App>, h: HeaderMap) -> Response {
    let o = app.office.clone();
    let r = work(move || {
        let who = actor(&o, &h)?;
        let desk = held(&o.desk);
        Ok(json!({
            "signed_in": who.is_some(), "first": desk.store.nobody_yet()?, "company": desk.company()?.name,
        }))
    });
    answer(r.await)
}
#[derive(Deserialize)]
struct SignIn {
    #[serde(default)]
    company: String,
    name: String,
    password: String,
}
fn enter(o: &Office, name: &str, password: &str) -> Answer<HeaderValue> {
    let desk = held(&o.desk);
    let (_, token) = desk
        .store
        .sign_in(&mut held(&o.guard), name, password, now().at)?;
    Ok(set_cookie(o, Some(&token)))
}
fn with_cookie(r: Answer<HeaderValue>) -> Response {
    match r {
        Ok(c) => ([(header::SET_COOKIE, c)], Body2(json!({"ok": true}))).into_response(),
        Err(e) => refuse(e),
    }
}
async fn first(State(app): State<App>, Body2(a): Body2<SignIn>) -> Response {
    let o = app.office.clone();
    let r = work(move || {
        {
            let mut desk = held(&o.desk);
            if !desk.store.nobody_yet()? {
                return Err(Refusal::Conflict(
                    "Somebody is already the administrator here. Sign in.".into(),
                ));
            }
            let company = a.company.trim();
            if company.is_empty() || company.chars().count() > 80 {
                return Err(Refusal::wrong("Type the name of the company."));
            }
            let name = desk.store.add_person(&a.name, &a.password, true)?;
            let who = Actor { name, admin: true };
            let mut c = desk.company()?;
            c.name = company.into();
            desk.store.write(vec![
                Op::Doc("company".into(), json!(c)),
                log(
                    &who,
                    now(),
                    "person",
                    None,
                    None,
                    json!({"who": who.name, "did": "became the first administrator"}),
                ),
            ])?;
        }
        enter(&o, &a.name, &a.password)
    });
    with_cookie(r.await)
}
async fn login(State(app): State<App>, Body2(a): Body2<SignIn>) -> Response {
    let o = app.office.clone();
    with_cookie(work(move || enter(&o, &a.name, &a.password)).await)
}
async fn logout(State(app): State<App>, h: HeaderMap) -> Response {
    let o = app.office.clone();
    let r = work(move || {
        if let Some(t) = token(&o, &h) {
            held(&o.desk).store.sign_out(&t)?;
        }
        Ok(set_cookie(&o, None))
    });
    with_cookie(r.await)
}
#[derive(Deserialize)]
struct NewPassword {
    old: String,
    password: String,
}
async fn password(State(app): State<App>, h: HeaderMap, Body2(a): Body2<NewPassword>) -> Response {
    let f = move |o: &Arc<Office>, who: &Actor| {
        {
            let mut desk = held(&o.desk);
            if desk.store.check_password(&who.name, &a.old)?.is_none() {
                return Err(Refusal::wrong("The password now is not right."));
            }
            desk.store
                .change_person(&who.name, None, None, Some(&a.password))?;
            note(&mut desk.store, who, &who.name, "changed the password")?;
        }
        enter(o, &who.name, &a.password)
    };
    signed(app, h, f, |c| with_cookie(Ok(c))).await
}
fn note(s: &mut impl Store, by: &Actor, who: &str, did: &str) -> Answer<()> {
    let op = log(
        by,
        now(),
        "person",
        None,
        None,
        json!({"who": who, "did": did}),
    );
    Ok(s.write(vec![op])?)
}
async fn people(State(app): State<App>, h: HeaderMap) -> Response {
    let f = |o: &Arc<Office>, who: &Actor| {
        admin(who)?;
        let people = held(&o.desk).store.people()?;
        Ok(json!({"people": people, "backups": o.backups()}))
    };
    signed(app, h, f, shown).await
}
#[derive(Deserialize)]
struct PersonChange {
    name: String,
    admin: Option<bool>,
    active: Option<bool>,
    password: Option<String>,
}
async fn add_person(
    State(app): State<App>,
    h: HeaderMap,
    Body2(a): Body2<PersonChange>,
) -> Response {
    let f = move |o: &Arc<Office>, who: &Actor| {
        admin(who)?;
        let mut desk = held(&o.desk);
        let name = desk.store.add_person(
            &a.name,
            a.password.as_deref().unwrap_or(""),
            a.admin.unwrap_or(false),
        )?;
        note(&mut desk.store, who, &name, "added")?;
        Ok(json!({"ok": true}))
    };
    signed(app, h, f, shown).await
}
async fn change_person(
    State(app): State<App>,
    h: HeaderMap,
    Body2(a): Body2<PersonChange>,
) -> Response {
    let f = move |o: &Arc<Office>, who: &Actor| {
        admin(who)?;
        let mut desk = held(&o.desk);
        desk.store
            .change_person(&a.name, a.admin, a.active, a.password.as_deref())?;
        let did = match (a.admin, a.active, a.password.is_some()) {
            (Some(true), ..) => "made administrator",
            (Some(false), ..) => "made user",
            (_, Some(true), _) => "switched on",
            (_, Some(false), _) => "switched off",
            _ => "got a new password",
        };
        note(&mut desk.store, who, &a.name, did)?;
        Ok(json!({"ok": true}))
    };
    signed(app, h, f, shown).await
}
async fn backup(State(app): State<App>, h: HeaderMap) -> Response {
    let f = |o: &Arc<Office>, who: &Actor| {
        admin(who)?;
        o.backup(now().today, true)?;
        Ok(json!({"ok": true}))
    };
    signed(app, h, f, shown).await
}

// ------------------------------------------------------------ set up and daily work
async fn setup(
    State(app): State<App>,
    Path(what): Path<String>,
    h: HeaderMap,
    Body2(a): Body2<Json>,
) -> Response {
    let f = move |o: &Arc<Office>, who: &Actor| match what.as_str() {
        "progress" => Ok(o.progress()),
        "info" => admin(who).and_then(|_| o.info()),
        "database" => o.set_database(who, &a),
        "quiet" => o.set_quiet(who, &a),
        "copy" => o.copy_again(who),
        "remove" => o.remove(who, &a),
        "start" => o.start(who),
        "clear" => admin(who).map(|_| o.clear()),
        _ => Err(Refusal::NotFound("There is no such step.".into())),
    };
    signed(app, h, f, shown).await
}
async fn upload(
    State(app): State<App>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
    bytes: Bytes,
) -> Response {
    let f = move |o: &Arc<Office>, who: &Actor| {
        o.upload(who, q.get("name").map_or("", String::as_str), &bytes)
    };
    signed(app, h, f, shown).await
}
async fn definitions(State(app): State<App>, h: HeaderMap, bytes: Bytes) -> Response {
    let f = move |o: &Arc<Office>, who: &Actor| o.load_definitions(who, &bytes);
    signed(app, h, f, shown).await
}
async fn desk(
    State(app): State<App>,
    Path(method): Path<String>,
    h: HeaderMap,
    Body2(a): Body2<Json>,
) -> Response {
    let f = move |o: &Arc<Office>, who: &Actor| {
        // Always the desk before the data, so two requests never wait for each other.
        let mut desk = held(&o.desk);
        let mut side = held(&o.side);
        desk.call(&mut *side, who, now(), &method, &a)
    };
    signed(app, h, f, |r| match r {
        Reply::Json(j) => shown(j),
        Reply::File(f) => {
            let name = format!("attachment; filename*=UTF-8''{}", percent(&f.name));
            let notes = percent(&json!(f.notes).to_string());
            Response::builder()
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(header::CONTENT_DISPOSITION, name)
                .header("x-notes", notes)
                .body(Body::from(f.bytes))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
    })
    .await
}
fn percent(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}
