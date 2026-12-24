//! The engine as a WebAssembly module with four plain functions, so no glue code is needed:
//! `room(len) -> ptr`, `call(ptr, len) -> ptr`, `length() -> len`, and the import `env.tell(ptr, len)`.
//! A message is a little-endian u32, that many bytes of JSON, then the bytes of the files the JSON lists.
#[path = "../../source/src/convert.rs"]
#[allow(dead_code)]
mod convert;
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
mod quick;
mod sqlite;
mod tables;

use app::desk::{local::Local, store::Memory, text::count, Actor, Come, Desk, Now, Reply};
use chrono::{DateTime, NaiveDate, Utc};
use model::{Database, Kind, Link, Table};
use serde::Deserialize;
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::sync::Arc;

#[cfg(target_arch = "wasm32")]
#[global_allocator]
static MEMORY: quick::Quick = quick::Quick::new();

/// Memory in a browser is short; the installed app has no such limit.
const MOST_ROWS: usize = 3_000_000;

#[derive(Deserialize)]
struct Listed {
    name: String,
    len: usize,
}
#[derive(Deserialize)]
struct Ask {
    /// `open` a company, or `call` the desk.
    op: String,
    now: DateTime<Utc>,
    today: NaiveDate,
    #[serde(default)]
    company: String,
    #[serde(default)]
    data: Vec<Listed>,
    #[serde(default)]
    books: Vec<Listed>,
    #[serde(default)]
    method: String,
    #[serde(default)]
    args: Json,
}
pub struct Page {
    desk: Desk<Memory>,
    engine: Local,
}
impl Default for Page {
    fn default() -> Self {
        Page {
            desk: Desk::new(Memory::default()),
            engine: Local::default(),
        }
    }
}
type Files<'a> = Vec<(String, &'a [u8])>;
/// step number, then what is being done
type Tell<'t> = &'t (dyn Fn(usize, &str) + Sync);

/// Every table, one after another; gives the links and what could not be read.
fn each_table(
    files: &Files,
    take: &mut dyn FnMut(Table),
) -> Result<(Vec<Link>, Vec<String>), String> {
    let mut links = vec![];
    let mut notes = vec![];
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut give = |mut t: Table| {
        let n = seen.entry(t.name.to_lowercase()).or_default();
        *n += 1;
        if *n > 1 {
            t.name = format!("{}_{n}", t.name);
        }
        take(t);
    };
    for (name, b) in files {
        if sqlite::is_sqlite(b) {
            let (l, left) =
                sqlite::each(b, MOST_ROWS, &mut give).map_err(|e| format!("{name}: {e}"))?;
            links.extend(l);
            if !left.is_empty() {
                notes.push(format!("Not read: {}.", left.join(", ")));
            }
        } else if b.starts_with(b"PK") || b.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) {
            tables::workbook(name, b)?.into_iter().for_each(&mut give);
        } else {
            give(tables::csv(name, b)?);
        }
    }
    if seen.is_empty() {
        return Err("No table was found in the data files.".into());
    }
    Ok((links, notes))
}
impl Page {
    fn open(&mut self, a: &Ask, data: Files, books: Files, tell: Tell) -> Result<Json, String> {
        tell(0, "");
        // Packed table by table for the search and read once more afterwards: memory in a browser is short.
        let mut store = find::Store::default();
        let (links, notes) = each_table(&data, &mut |t| store.add(t))?;
        store.declared_links = links;
        let rows: usize = store.tables.iter().map(|t| t.rows).sum();
        tell(
            1,
            &format!(
                "{}, {}. {}",
                count(store.tables.len(), "table"),
                count(rows, "row"),
                notes.join(" ")
            ),
        );
        let read: Vec<_> = books.iter().map(|(n, b)| book::read(n, b)).collect();
        let bad: Vec<_> = read
            .iter()
            .filter_map(|b| b.problem.as_ref().map(|p| format!("{}: {p}", b.name)))
            .collect();
        let regions = book::regions(&read);
        if regions.is_empty() {
            return Err(format!(
                "No list was found in the Excel files. {}",
                bad.join(" ")
            ));
        }
        let lines: usize = regions.iter().map(|r| r.rows.len()).sum();
        tell(
            2,
            &format!(
                "{}, {}. {}",
                count(regions.len(), "list"),
                count(lines, "row"),
                bad.join(" ")
            ),
        );
        let found = find::find_in(&store, &regions, &find::Opts::default(), &|_, part| {
            let (part, next, say) = app::desk::progress(&regions, part);
            tell(9, &say);
            tell(10, &format!("{part} {next}"));
        });
        drop(store);
        let mut db = Database::default();
        db.declared_links = each_table(&data, &mut |t| db.tables.push(t))?.0;
        tell(3, &format!("{} reports", found.len()));
        let db = Arc::new(db);
        let mut fresh = Page {
            engine: Local {
                db: db.clone(),
                regions: regions
                    .into_iter()
                    .map(|r| (r.id.clone(), Arc::new(r)))
                    .collect(),
                books: books
                    .iter()
                    .map(|(n, b)| (n.clone(), Arc::new(b.to_vec())))
                    .collect(),
            },
            ..Page::default()
        };
        let mut say = |e: app::desk::Refusal| e.json()["error"].as_str().unwrap_or("").to_string();
        let when = Now {
            at: a.now,
            today: a.today,
        };
        fresh
            .desk
            .install(
                &mut fresh.engine,
                &visitor(),
                when,
                &db,
                found,
                Come::Search,
                |t| tell(9, t),
            )
            .map_err(&mut say)?;
        let c = json!({ "name": a.company });
        fresh
            .desk
            .call(&mut fresh.engine, &visitor(), when, "settings", &c)
            .map_err(&mut say)?;
        let last = fresh.last_day(a.today);
        *self = fresh;
        Ok(json!({ "last": last }))
    }
    /// The newest date a report has rows for, not after today: a good day to start on.
    fn last_day(&self, today: NaiveDate) -> Option<NaiveDate> {
        let ids = self.desk.report_ids().ok()?;
        let day = |id: &String| {
            let r = self.desk.report(id).ok()?;
            let rule = r.finding.rowset?;
            let model::Expr::Col { alias, column } = rule.day?.date else {
                return None;
            };
            if alias != "row" {
                return None;
            }
            let t = self
                .engine
                .db
                .tables
                .iter()
                .find(|t| t.name == rule.table)?;
            let c = t.columns.iter().find(|c| c.name == column)?;
            if !matches!(c.kind, Kind::Date | Kind::DateTime) {
                return None;
            }
            c.cells
                .iter()
                .filter_map(|v| v.as_date())
                .filter(|d| *d <= today)
                .max()
        };
        ids.iter().filter_map(day).max()
    }
}
fn visitor() -> Actor {
    Actor {
        name: "You".into(),
        admin: true,
    }
}
fn message(head: Json, files: &[&[u8]]) -> Vec<u8> {
    let j = head.to_string().into_bytes();
    let mut out = (j.len() as u32).to_le_bytes().to_vec();
    out.extend(j);
    for f in files {
        out.extend_from_slice(f);
    }
    out
}
pub fn answer(page: &mut Page, m: &[u8], tell: Tell) -> Vec<u8> {
    let fail = |status: u16, e: Json| message(json!({"status": status, "body": e}), &[]);
    let wrong = |s: &str| fail(400, json!({ "error": s }));
    let Some(n) = m
        .get(..4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    else {
        return wrong("empty message");
    };
    let Some(a) = m
        .get(4..4 + n)
        .and_then(|j| serde_json::from_slice::<Ask>(j).ok())
    else {
        return wrong("The request was not understood.");
    };
    let mut rest = &m[4 + n..];
    let mut take = |l: &[Listed]| -> Option<Files> {
        l.iter()
            .map(|f| {
                let (x, r) = rest.split_at_checked(f.len)?;
                rest = r;
                Some((f.name.clone(), x))
            })
            .collect()
    };
    let (Some(data), Some(books)) = (take(&a.data), take(&a.books)) else {
        return wrong("The files did not arrive whole.");
    };
    if a.op == "open" {
        return match page.open(&a, data, books, tell) {
            Ok(j) => message(json!({"status": 200, "body": j}), &[]),
            Err(e) => wrong(&e),
        };
    }
    let when = Now {
        at: a.now,
        today: a.today,
    };
    let Page { desk, engine } = page;
    let args = if a.args.is_null() { json!({}) } else { a.args };
    match desk.call(engine, &visitor(), when, &a.method, &args) {
        Ok(Reply::Json(j)) => message(json!({"status": 200, "body": j}), &[]),
        Ok(Reply::File(f)) => message(
            json!({"status": 200, "file": f.name, "notes": f.notes}),
            &[&f.bytes],
        ),
        Err(e) => fail(e.status(), e.json()),
    }
}

#[cfg(target_arch = "wasm32")]
mod door {
    use super::*;
    use std::cell::RefCell;
    thread_local! {
        static PAGE: RefCell<Page> = RefCell::default();
        static ANSWER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }
    #[link(wasm_import_module = "env")]
    extern "C" {
        fn tell(step: u32, ptr: *const u8, len: usize);
    }
    fn say(step: usize, s: &str) {
        // Safe: the page copies the text before it returns.
        unsafe { tell(step as u32, s.as_ptr(), s.len()) }
    }
    /// Memory for a message; `call` takes it back.
    #[no_mangle]
    pub extern "C" fn room(len: usize) -> *mut u8 {
        let b = vec![0u8; len].into_boxed_slice();
        Box::into_raw(b) as *mut u8
    }
    /// # Safety
    /// `ptr` and `len` are those of one `room`, used once.
    #[no_mangle]
    pub unsafe extern "C" fn call(ptr: *mut u8, len: usize) -> *const u8 {
        std::panic::set_hook(Box::new(|p| say(99, &p.to_string())));
        let m = Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len));
        let out = PAGE.with_borrow_mut(|p| answer(p, &m, &say));
        ANSWER.with_borrow_mut(|a| {
            *a = out;
            a.as_ptr()
        })
    }
    #[no_mangle]
    pub extern "C" fn length() -> usize {
        ANSWER.with_borrow(Vec::len)
    }
}
