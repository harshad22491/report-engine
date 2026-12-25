//! A small copy of a database server, for SELECTs that were written and proven in SQLite. They run on the copy as
//! they are; nothing translates them. Only the tables and columns they name are read, through the plan of `source`
//! that keeps to indexes, and the copy says when it was made.
use super::auth;
use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use model::*;
use rusqlite::types::Value as Lite;
use serde::{Deserialize, Serialize};
use source::plan::{How, Progress, Step};
use source::{Catalog, Source, TableInfo};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// A table up to here may be read from end to end when no index leads to the dates.
const WHOLE_ROWS: u64 = 1_000_000;
const NOTE: &str = "copy.json";

/// What is known about the copy; kept beside it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub file: String,
    /// When the reading began: what was entered later is not in it.
    pub at: DateTime<Utc>,
    /// The same moment as a date on this computer.
    pub day: NaiveDate,
    /// Which database it is of.
    pub of: String,
    /// The SELECTs it was made for.
    pub queries: Vec<String>,
    /// The columns they give.
    pub gives: Vec<String>,
    pub tables: Vec<String>,
    pub rows: u64,
    pub seconds: f64,
}
impl Note {
    pub fn load(dir: &Path) -> Option<Note> {
        let n: Note = serde_json::from_slice(&std::fs::read(dir.join(NOTE)).ok()?).ok()?;
        dir.join(&n.file).is_file().then_some(n)
    }
}
/// The hours in which the server is left alone; they may pass midnight.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quiet {
    pub from: NaiveTime,
    pub to: NaiveTime,
}
impl Quiet {
    pub fn holds(&self, t: NaiveTime) -> bool {
        match self.from <= self.to {
            true => self.from <= t && t < self.to,
            false => t >= self.from || t < self.to,
        }
    }
    pub fn say(&self) -> String {
        format!(
            "Between {} and {} the server is left alone, as set under Set up.",
            self.from.format("%H:%M"),
            self.to.format("%H:%M")
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Part {
    /// A name or a word of SQL, in small letters.
    Word(String),
    Text(String),
    Sign(char),
}
fn parts(q: &str) -> Vec<Part> {
    let c: Vec<char> = q.chars().collect();
    let (mut out, mut i) = (vec![], 0);
    while i < c.len() {
        let close = match c[i] {
            '\'' | '"' | '`' => Some(c[i]),
            '[' => Some(']'),
            _ => None,
        };
        let two = (c[i], c.get(i + 1).copied().unwrap_or(' '));
        if two == ('-', '-') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if two == ('/', '*') {
            i += 2;
            while i + 1 < c.len() && (c[i], c[i + 1]) != ('*', '/') {
                i += 1;
            }
            i += 2;
        } else if let Some(z) = close {
            let from = i + 1;
            i = from;
            while i < c.len() && c[i] != z {
                i += 1;
            }
            let t: String = c[from.min(i)..i].iter().collect();
            out.push(match z {
                '\'' => Part::Text(t),
                _ => Part::Word(t.to_lowercase()),
            });
            i += 1;
        } else if c[i].is_alphanumeric() || c[i] == '_' {
            let from = i;
            while i < c.len() && (c[i].is_alphanumeric() || "_$#".contains(c[i])) {
                i += 1;
            }
            let t: String = c[from..i].iter().collect();
            out.push(Part::Word(t.to_lowercase()));
        } else {
            if !c[i].is_whitespace() {
                out.push(Part::Sign(c[i]));
            }
            i += 1;
        }
    }
    out
}
/// What the SELECTs say about the database.
#[derive(Debug, Default)]
struct Names {
    words: HashSet<String>,
    /// Columns that are not named can change the rows: `SELECT DISTINCT *`.
    all: bool,
    /// How a yes-or-no column is written where the SELECTs were proven: `active = 't'`.
    yes_no: HashMap<String, (&'static str, &'static str)>,
}
const YES_NO: [(&str, &str); 8] = [
    ("t", "f"),
    ("T", "F"),
    ("true", "false"),
    ("TRUE", "FALSE"),
    ("y", "n"),
    ("Y", "N"),
    ("yes", "no"),
    ("Yes", "No"),
];
fn names(queries: &[String]) -> Names {
    let mut out = Names::default();
    for q in queries {
        let p = parts(q);
        let word =
            |i: usize, all: &[&str]| matches!(&p[i], Part::Word(w) if all.contains(&w.as_str()));
        let star = (1..p.len()).any(|i| {
            p[i] == Part::Sign('*')
                && (word(i - 1, &["select", "distinct", "all"])
                    || matches!(p[i - 1], Part::Sign(',' | '.')))
        });
        let whole = ["distinct", "union", "except", "intersect"];
        out.all |= (0..p.len()).any(|i| word(i, &["natural"]) || star && word(i, &whole));
        for (i, x) in p.iter().enumerate() {
            let Part::Word(w) = x else { continue };
            out.words.insert(w.clone());
            // `active = 't'`, `active IN ('t')`, `COALESCE(active, 'f')`
            let near = p[i + 1..].iter().take(4).find(|y| {
                !matches!(y, Part::Sign(_))
                    && !matches!(y, Part::Word(w) if ["in", "not", "is"].contains(&w.as_str()))
            });
            if let Some(Part::Text(t)) = near {
                if let Some(form) = YES_NO.iter().find(|f| f.0 == t || f.1 == t) {
                    out.yes_no.entry(w.clone()).or_insert(*form);
                }
            }
        }
    }
    out
}
/// The tables the SELECTs name. A name too many costs a table; one that two schemas have is not guessed.
fn wanted(cat: &Catalog, words: &HashSet<String>) -> Result<Vec<TableInfo>, String> {
    let mut out: Vec<TableInfo> = vec![];
    for t in &cat.tables {
        let bare = t.table.to_lowercase();
        if !words.contains(&bare) {
            continue;
        }
        if let Some(o) = out.iter().find(|o| o.table.to_lowercase() == bare) {
            return Err(format!("Two tables of the database are called {}: {} and {}. A login that sees only the right one settles it.", t.table, o.name, t.name));
        }
        out.push(t.clone());
    }
    match out.is_empty() {
        true => Err("None of the tables in the definitions is in this database.".into()),
        false => Ok(out),
    }
}

/// Reads the server and writes the copy. `regions`: the old workbooks, which say how far back to go.
pub fn make(
    s: &mut dyn Source,
    dir: &Path,
    regions: &[Region],
    mut note: Note,
    say: &mut dyn FnMut(String),
) -> Result<Note, String> {
    let wrong = |e: source::Error| super::office::sentence(&e.to_string());
    let cat = s.catalog().map_err(wrong)?;
    let Names {
        mut words,
        all,
        yes_no,
    } = names(&note.queries);
    words.extend(note.gives.iter().map(|w| w.to_lowercase()));
    let tables = wanted(&cat, &words)?;
    let here = |n: &String| tables.iter().any(|t| &t.name == n);
    let cat = Catalog {
        links: (cat.links.iter())
            .filter(|l| here(&l.from_table) && here(&l.to_table))
            .cloned()
            .collect(),
        tables,
    };
    let mut hints = source::plan::Hints::from_regions(regions);
    hints.to = hints.to.max(Some(note.day));
    let mut tell = |p: &Progress| {
        say(format!("{} of {} tables: {}", p.done, p.of, p.doing));
        true
    };
    let mut plan = source::plan::plan_copy(s, &cat, &hints, &mut tell).map_err(wrong)?;
    plan.steps.retain(|x| !x.heavy);
    for t in &cat.tables {
        if plan.steps.iter().any(|x| x.table == t.name) {
            continue;
        }
        if t.rows.is_some_and(|n| n > WHOLE_ROWS) {
            return Err(format!("The table {} is too big to read as a whole, and no index leads to its dates. Definitions written for this kind of server do not need a copy.", t.name));
        }
        plan.steps.push(Step {
            table: t.name.clone(),
            how: How::Whole,
            left_out: vec![],
            rows: t.rows.unwrap_or(0),
            bytes: t.bytes.unwrap_or(0),
            seconds: 1.0,
            heavy: false,
            why: String::new(),
        });
    }
    // Columns nobody asks for stay behind, and one that is asked for comes even when it is always empty.
    for x in &mut plan.steps {
        let Some(t) = cat.table(&x.table) else {
            continue;
        };
        let by = match &x.how {
            How::Days { column, .. } | How::Keys { column, .. } => Some(column.clone()),
            _ => None,
        };
        let linked = |c: &String| {
            let ends = cat.links.iter().chain(&plan.links);
            ends.into_iter().any(|l| {
                l.from_table == t.name && l.from_columns.contains(c)
                    || l.to_table == t.name && l.to_columns.contains(c)
            })
        };
        let named = |c: &String| words.contains(&c.to_lowercase());
        x.left_out.retain(|c| !named(c));
        if !all {
            for c in &t.columns {
                let keep = named(&c.name)
                    || c.primary_key
                    || by.as_ref() == Some(&c.name)
                    || linked(&c.name);
                if !keep && !x.left_out.contains(&c.name) {
                    x.left_out.push(c.name.clone());
                }
            }
        }
    }
    let got = source::plan::copy(s, &cat, &plan, &[], &mut tell).map_err(wrong)?;
    if let Some((t, why)) = got.left.first() {
        return Err(format!("The table {t} could not be copied: {why}."));
    }
    if let Some(t) =
        (cat.tables.iter()).find(|t| !got.database.tables.iter().any(|x| x.name == t.name))
    {
        return Err(format!("The table {} could not be copied.", t.name));
    }
    let tag = auth::random::<4>().map_err(|_| "no random numbers")?;
    note.file = format!("copy-{}.db", auth::hex(&tag));
    write(&dir.join(&note.file), &got.database, &cat, &yes_no)
        .map_err(|e| format!("The copy of the database could not be written: {e}"))?;
    note.tables = cat.tables.iter().map(|t| t.table.clone()).collect();
    (note.rows, note.seconds) = (got.rows, got.seconds);
    // A new file each time: the old one may still be open. The note says which one counts.
    let half = dir.join("copy.json.part");
    std::fs::write(&half, serde_json::json!(note).to_string())
        .and_then(|_| std::fs::rename(&half, dir.join(NOTE)))
        .map_err(|e| format!("The copy of the database could not be kept: {}", e.kind()))?;
    tidy(dir, Some(&note.file));
    Ok(note)
}
/// Old copies go, except the one that counts.
pub fn tidy(dir: &Path, but: Option<&str>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with("copy-") && n.contains(".db") && Some(n.as_str()) != but {
            let _ = std::fs::remove_file(e.path());
        }
    }
}
fn write(
    path: &Path,
    db: &Database,
    cat: &Catalog,
    yes_no: &HashMap<String, (&'static str, &'static str)>,
) -> rusqlite::Result<()> {
    let q = |n: &str| format!("\"{}\"", n.replace('"', "\"\""));
    let mut c = rusqlite::Connection::open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    c.execute_batch("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF;")?;
    let tx = c.transaction()?;
    for t in &db.tables {
        let info = cat.table(&t.name);
        let name = q(info.map_or(&t.name, |i| &i.table));
        let defs: Vec<String> = (t.columns.iter())
            .map(|c| {
                let kind = match c.kind {
                    Kind::Bool => "BOOLEAN",
                    Kind::Int => "BIGINT",
                    Kind::Num => "DOUBLE",
                    Kind::Date => "DATE",
                    Kind::DateTime => "DATETIME",
                    Kind::Text => "TEXT",
                };
                format!("{} {kind}", q(&c.name))
            })
            .collect();
        tx.execute_batch(&format!("CREATE TABLE {name} ({})", defs.join(", ")))?;
        let marks = vec!["?"; t.columns.len()].join(",");
        let mut put = tx.prepare(&format!("INSERT INTO {name} VALUES ({marks})"))?;
        let forms: Vec<_> = (t.columns.iter())
            .map(|c| yes_no.get(&c.name.to_lowercase()))
            .collect();
        for r in 0..t.rows {
            for (i, c) in t.columns.iter().enumerate() {
                let v = match (&c.cells[r], forms[i]) {
                    (Value::Bool(b), Some(f)) => Lite::Text(if *b { f.0 } else { f.1 }.into()),
                    (v, _) => cell(v),
                };
                put.raw_bind_parameter(i + 1, v)?;
            }
            put.raw_execute()?;
        }
        let key: Vec<String> = (info.iter())
            .flat_map(|i| &i.columns)
            .filter(|c| c.primary_key)
            .map(|c| c.name.clone())
            .collect();
        let has = |x: &&Vec<String>| {
            !x.is_empty() && (x.iter()).all(|c| t.columns.iter().any(|y| &y.name == c))
        };
        let ways = info.iter().flat_map(|i| &i.indexes).chain([&key]);
        let mut ways: Vec<_> = ways.filter(has).collect();
        ways.sort();
        ways.dedup();
        for (n, way) in ways.into_iter().enumerate() {
            let on: Vec<String> = way.iter().map(|c| q(c)).collect();
            let own = q(&format!("way {n} {}", t.name));
            tx.execute_batch(&format!("CREATE INDEX {own} ON {name} ({})", on.join(", ")))?;
        }
    }
    tx.commit()?;
    c.execute_batch("ANALYZE")
}
/// Dates are texts in SQLite: `2026-07-01`, and with a time where the server keeps one.
fn cell(v: &Value) -> Lite {
    match v {
        Value::Null => Lite::Null,
        Value::Bool(b) => Lite::Integer(i64::from(*b)),
        Value::Int(i) => Lite::Integer(*i),
        Value::Num(n) => Lite::Real(*n),
        Value::Text(t) => Lite::Text(t.to_string()),
        Value::Date(d) => Lite::Text(d.to_string()),
        Value::DateTime(d) => Lite::Text(d.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_of_a_select() {
        let q = "SELECT f.id, \"Room No\", COUNT(*) -- not Hidden\n FROM Folio f JOIN [Guest] g ON g.id = f.guest * 2 WHERE x = 'Word' /* nor This */";
        let n = names(&[q.into()]);
        for x in ["folio", "guest", "room no", "id", "x"] {
            assert!(n.words.contains(x), "{x}");
        }
        for x in ["hidden", "word", "this"] {
            assert!(!n.words.contains(x), "{x}");
        }
        assert!(!n.all);
        let all = |q: &str| names(&[q.into()]).all;
        // what a star brings along unnamed cannot matter, unless rows are told apart by it
        assert!(!all("WITH a AS (SELECT f.* FROM f) SELECT id FROM a"));
        assert!(all("SELECT DISTINCT * FROM f"));
        assert!(all("SELECT * FROM f UNION SELECT * FROM g"));
        assert!(all("SELECT id FROM f NATURAL JOIN g"));
        assert!(!all("SELECT DISTINCT a * b FROM f"));
    }
    #[test]
    fn yes_and_no_as_the_select_writes_them() {
        let form = |q: &str| names(&[q.into()]).yes_no.get("open").copied();
        assert_eq!(form("SELECT 1 FROM r WHERE open = 't'"), Some(("t", "f")));
        assert_eq!(
            form("SELECT 1 FROM r WHERE r.open IN ('N')"),
            Some(("Y", "N"))
        );
        assert_eq!(
            form("SELECT 1 FROM r WHERE COALESCE(open, 'f') = 't'"),
            Some(("t", "f"))
        );
        assert_eq!(form("SELECT 1 FROM r WHERE open = 1 AND kind = 't'"), None);
    }
    #[test]
    fn the_copy_holds_what_the_selects_name_and_answers_like_the_server() {
        let dir = std::env::temp_dir().join(format!("mirror-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let place = dir.join("server.sqlite");
        let c = rusqlite::Connection::open(&place).unwrap();
        c.execute_batch(
            "CREATE TABLE loan (id INTEGER PRIMARY KEY, out_on DATETIME, reader INT, lost BOOLEAN, fee DECIMAL(9,2));
             CREATE TABLE reader (id INTEGER PRIMARY KEY, name TEXT, secret TEXT);
             CREATE TABLE diary (id INTEGER, words TEXT);
             INSERT INTO reader VALUES (1, 'Ann', 'hash'), (2, 'Bo ', 'hash');
             INSERT INTO loan VALUES (1, '2026-07-01 18:30:00', 1, 0, 2.5), (2, '2026-07-02 00:00:00', 2, 1, NULL),
                 (3, '2026-07-03 09:00:00', 2, 0, 1);",
        )
        .unwrap();
        drop(c);
        let on = "FROM loan l JOIN reader r ON r.id = l.reader WHERE date(l.out_on) BETWEEN :from AND :to ORDER BY 1";
        let server = format!("SELECT l.id, date(l.out_on), r.name, l.fee, l.lost {on}");
        let copied = format!("WITH l0 AS (SELECT r.* FROM reader r) SELECT l.id, date(l.out_on), r.name, l.fee, l.lost = 't' {on}");
        let day = NaiveDate::from_ymd_opt(2026, 7, 4).unwrap();
        let note = Note {
            day,
            queries: vec![copied.clone()],
            ..Note::default()
        };
        let open = |p: &Path| source::open(&p.to_string_lossy()).unwrap();
        let mut s = open(&place);
        let n = make(s.as_mut(), &dir, &[], note.clone(), &mut |_| {}).unwrap();
        assert_eq!(n.tables, ["loan", "reader"]);
        assert_eq!(Note::load(&dir).unwrap().file, n.file);
        let mut m = open(&dir.join(&n.file));
        let columns = m.catalog().unwrap();
        assert!(columns.table("reader").unwrap().column("secret").is_none());
        let from = day - chrono::Days::new(3);
        let to = day - chrono::Days::new(2);
        let cells = |t: Table| -> Vec<Vec<String>> {
            let one = |v: &Value| match v {
                Value::Bool(b) => i64::from(*b).to_string(),
                v => format!(
                    "{:?}",
                    v.as_f64().map_or(format!("{v:?}"), |n| n.to_string())
                ),
            };
            let all = t.columns.iter().map(|c| c.cells.iter().map(one).collect());
            all.collect()
        };
        let a = cells(s.select(&server, from, to).unwrap().table);
        let mut b = cells(m.select(&copied, from, to).unwrap().table);
        assert_eq!(a[..4], b[..4]);
        assert_eq!(b.pop().unwrap().len(), 2);
        // The next copy takes the place of the first.
        drop(m);
        let k = make(s.as_mut(), &dir, &[], note.clone(), &mut |_| {}).unwrap();
        assert!(!dir.join(&n.file).exists() && dir.join(&k.file).exists());
        let other = Note {
            queries: vec!["SELECT 1 FROM elsewhere".into()],
            ..note
        };
        let e = make(s.as_mut(), &dir, &[], other, &mut |_| {}).unwrap_err();
        assert!(e.contains("None of the tables"), "{e}");
        assert!(
            dir.join(&k.file).exists(),
            "a failed copy leaves the old one"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn quiet_hours_may_pass_midnight() {
        let t = |h| NaiveTime::from_hms_opt(h, 0, 0).unwrap();
        let day = Quiet {
            from: t(9),
            to: t(18),
        };
        assert!(day.holds(t(9)) && day.holds(t(17)) && !day.holds(t(18)) && !day.holds(t(3)));
        let night = Quiet {
            from: t(22),
            to: t(6),
        };
        assert!(night.holds(t(23)) && night.holds(t(5)) && !night.holds(t(6)));
    }
}
