//! Makes the work folder: everything the analyst may see, as plain text, without the dates kept aside.
use crate::ask::{mask_of, save_mask, short};
use crate::dates::Dates;
use crate::hint;
use crate::join::{groups, piece_of, together};
use crate::mask::{amounts, Mask};
use crate::values::{of_field, read, Values};
use crate::work::{aside, random, regions, split, Private, Report, Work};
use crate::{text, Args, Res};
use find::cell::{cmp, decimals, key, number, show, Key, BLANK};
use find::reg::{Is, Reg};
use model::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

const SKILL: &str = include_str!("../../../analyst/SKILL.md");

/// `Dispatch Register 26-27.xlsx / Jul / 1` -> `dispatch-register-26-27`, with more of the name when it is taken.
fn names(regions: &[Region]) -> Vec<String> {
    let slug = |s: &str| {
        let mut o = String::new();
        for c in s.chars() {
            if c.is_ascii_alphanumeric() {
                o.push(c.to_ascii_lowercase());
            } else if !o.ends_with('-') && !o.is_empty() {
                o.push('-');
            }
        }
        o.trim_matches('-').chars().take(50).collect::<String>()
    };
    let stem = |r: &Region| {
        let w = &r.workbook;
        slug(w.rsplit_once('.').map_or(w.as_str(), |x| x.0))
    };
    let mut out: Vec<String> = vec![];
    for r in regions {
        let one = regions.iter().filter(|o| o.workbook == r.workbook).count() == 1;
        let file = r
            .workbook
            .rsplit_once('.')
            .map_or(r.workbook.as_str(), |x| x.0);
        let rest =
            r.id.strip_prefix(r.workbook.as_str())
                .or(r.id.strip_prefix(file))
                .unwrap_or(&r.id);
        let mut n = stem(r);
        if n.is_empty() {
            n = "report".into();
        }
        if !one {
            let more = slug(rest);
            if !more.is_empty() {
                n = format!("{n}-{more}");
            }
        }
        let mut k = 2;
        let base = n.clone();
        while out.contains(&n) {
            n = format!("{base}-{k}");
            k += 1;
        }
        out.push(n);
    }
    out
}

pub fn open(a: &[String]) -> Res<()> {
    let a = Args::new(a, &["mask", "scale", "no-find", "apart"])?;
    a.only(&[
        "db", "books", "work", "mask", "scale", "show", "hide", "no-find", "apart",
    ])?;
    let need = |n: &str| {
        a.get(n)
            .ok_or(format!("--{n} is missing; `engine setup` shows how"))
    };
    let mut db = need("db")?.to_string();
    if let Some(v) = db.strip_prefix("env:") {
        db = std::env::var(v).map_err(|_| format!("there is no environment variable {v}"))?;
    }
    if !db.contains("://") && !db.starts_with("odbc:") {
        db = std::fs::canonicalize(&db)
            .map_err(|e| format!("{db}: {e}"))?
            .to_string_lossy()
            .to_string();
    }
    let books: PathBuf =
        std::fs::canonicalize(need("books")?).map_err(|e| format!("--books: {e}"))?;
    let dir = PathBuf::from(need("work")?);
    let old = Work::find(a.get("work")).ok().filter(|w| w.dir == dir);
    if books.starts_with(std::path::absolute(&dir).map_err(text)?) {
        return Err(
            "the workbooks must not lie in the work folder: they hold the dates kept aside".into(),
        );
    }

    eprintln!("Reading the workbooks");
    let mut raws = regions(&books)?;
    raws.retain(|r| Reg::new(r).n() > 0);
    if raws.is_empty() {
        return Err("no lists were found in these workbooks".into());
    }
    let mut more: Vec<(Vec<String>, bool)> = vec![(vec![], false); raws.len()];
    if !a.has("apart") {
        let groups = groups(&raws);
        more = groups
            .iter()
            .map(|g| {
                let ids = g.of[1..].iter().map(|i| raws[*i].id.clone());
                (ids.collect(), g.sheets)
            })
            .collect();
        raws = groups
            .iter()
            .map(|g| {
                let parts: Vec<&Region> = g.of.iter().map(|i| &raws[*i]).collect();
                together(&parts, g.sheets)
            })
            .collect();
    }
    let reports: Vec<Report> = raws
        .iter()
        .zip(more)
        .map(|(raw, (more, sheets))| {
            let (day, cut) = split(&mut Reg::new(raw));
            Report {
                name: String::new(),
                region: raw.id.clone(),
                more,
                sheets,
                day,
                cut,
            }
        })
        .collect();
    let p = Private {
        db: db.clone(),
        books: books.clone(),
        mask: a.has("mask"),
        scale: a.has("scale"),
        show: a.all("show"),
        hide: a.all("hide"),
        // the same made-up words when a folder is opened again
        secret: old.as_ref().map_or_else(random, |w| w.p.secret),
        reports,
    };
    let mut w = Work::create(&dir, p)?;

    // only the open dates from here on
    let seen: Vec<Region> = raws
        .iter()
        .zip(&w.p.reports)
        .map(|(raw, r)| {
            let mut reg = Reg::new(raw);
            let kept = aside(&mut reg, r);
            let keep: HashSet<usize> = (0..reg.n())
                .filter(|i| !kept[*i])
                .map(|i| reg.rec[i])
                .collect();
            let mut o = raw.clone();
            let mut i = 0;
            o.rows.retain(|_| {
                i += 1;
                keep.contains(&(i - 1))
            });
            o
        })
        .collect();

    eprintln!("Reading the database");
    let (data, mut left) = read(&db, &seen)?;
    let values = Values::new(&data);
    std::fs::write(w.private.join("values.bin"), values.save()).map_err(text)?;
    let mut m = mask_of(&w);
    let readable = if w.p.mask {
        m.learn(&data, &w.p.show, &w.p.hide)
    } else {
        vec![]
    };
    left.iter_mut().for_each(|l| *l = m.message(l, ""));
    // from here on headings, sheets and files are called as the analyst sees them
    let real: Vec<Vec<String>> = raws
        .iter()
        .map(|r| r.fields.iter().map(|f| f.heading.clone()).collect())
        .collect();
    let raws: Vec<Region> = raws.iter().map(|r| m.region(r)).collect();
    let seen: Vec<Region> = seen.iter().map(|r| m.region(r)).collect();
    for (r, name) in w.p.reports.iter_mut().zip(names(&raws)) {
        r.name = name;
    }
    w.keep("private.json", &w.p)?;
    let moved = match &old {
        Some(o) if w.p.mask => carry(&w, &o.p.reports, &real, &mut m)?,
        _ => vec![],
    };
    save_mask(&w, &mut m)?;
    w.p.reports = w.p.reports.iter().map(|r| r.told(&mut m)).collect();

    let mut source = source::open(&db).map_err(text)?;
    let dialect = source.dialect();
    let kept = yes_no_columns(source.as_mut(), &data);
    let dates = crate::dates::columns(source.as_mut(), &data);
    drop(source);
    w.write("schema.md", &schema(&data, &left, &kept, &dates, &mut m))?;
    w.write(".claude/skills/setup-company/SKILL.md", SKILL)?;
    w.write(".claude/settings.json", &settings(&w, &books, &db)?)?;
    let pages = Pages {
        w: &w,
        raws: &raws,
        seen: &seen,
        values: &values,
        data: &data,
        dates: &dates,
        dialect,
    };
    let search = !a.has("no-find");
    // the folder is of use at once; the finder may need a while
    let first = pages.write(None, None, search, &mut m)?;
    save_mask(&w, &mut m)?;
    println!("Work folder: {}\n{}", w.dir.display(), pages.list());
    if w.p.mask {
        println!("Masking is on. These text columns stay readable; look through them, and open again with --hide TABLE.COLUMN for any that names a person:\n  {}", readable.join(", "));
    }
    if !moved.is_empty() {
        println!("Other words are masked than before. These definitions were kept and written with the names shown now; run `engine prove` on them again: {}", moved.join(", "));
    }
    if !left.is_empty() {
        println!(
            "{} tables were not read whole; see the end of schema.md",
            left.len()
        );
    }
    println!(
        "Next: cd {} && claude, then type /setup-company",
        w.dir.display()
    );
    if search {
        println!(
            "The analyst can start; the finder goes on here and adds what it finds to reports/."
        );
        let tell = |s: &str, p: f32| eprintln!("Looking for rules: {:.0}% {s}", p * 100.0);
        let found = find::find(&data, &seen, &find::Opts::default(), &tell);
        // names made up meanwhile by `ask` stay known
        let mut m = mask_of(&w);
        pages.write(Some(&found), Some(&first), false, &mut m)?;
        save_mask(&w, &mut m)?;
        println!("Done.");
    }
    Ok(())
}

/// The folder is opened again and other words are masked now: the definitions go along, under the new name of
/// their report and with the headings as they are shown now. Answers which.
fn carry(w: &Work, old: &[Report], real: &[Vec<String>], m: &mut Mask) -> Res<Vec<String>> {
    let dir = w.dir.join("reports");
    let file = |name: &str, end: &str| dir.join(format!("{name}.{end}"));
    let read = |name: &str| -> Option<[Option<String>; 2]> {
        let of = |end: &str| std::fs::read_to_string(file(name, end)).ok();
        Some([Some(of("toml")?), of("sql")])
    };
    let todo = |p: &[Option<String>; 2]| p[0].as_ref().map_or(0, |t| t.matches("\"open\"").count());
    let (mut out, mut away, mut new) = (vec![], vec![], vec![]);
    for (r, real) in w.p.reports.iter().zip(real) {
        let Some(o) = old
            .iter()
            .find(|o| o.region == r.region && !o.name.is_empty())
        else {
            continue;
        };
        let mut pairs = vec![(o.name.as_str(), read(&o.name))];
        // written before the masks changed the last time
        if old.iter().all(|x| x.name != r.name) {
            pairs.push((r.name.as_str(), read(&r.name)));
        }
        let mut pairs: Vec<_> = pairs
            .into_iter()
            .filter_map(|(n, p)| Some((n, p?)))
            .collect();
        // the one with less left to do
        pairs.sort_by_key(|(n, p)| (todo(p), *n != r.name));
        for (k, (name, pair)) in pairs.iter().enumerate() {
            let to = match k {
                0 => r.name.clone(),
                _ => format!("{}.other", r.name),
            };
            for (end, s) in ["toml", "sql"].iter().zip(pair) {
                let Some(s) = s else { continue };
                let t = m.renamed(s, real, *end == "sql");
                if t.trim_end() != s.trim_end() || **name != to {
                    away.push(file(name, end));
                    new.push((file(&to, end), t));
                    if !out.contains(&r.name) {
                        out.push(r.name.clone());
                    }
                }
            }
        }
        if o.name != r.name {
            // our own pages, written anew under the new name
            let _ = std::fs::remove_file(file(&o.name, "md"));
            let _ = std::fs::remove_file(w.dir.join(format!("books/{}.csv", o.name)));
            let _ = std::fs::remove_file(w.dir.join(format!("diff/{}.tsv", o.name)));
        }
    }
    // names may change places: all away first
    for f in &away {
        std::fs::remove_file(f).map_err(text)?;
    }
    for (f, s) in &new {
        std::fs::write(f, s).map_err(text)?;
    }
    // the list of what was asked may hold words that were shown until now
    let log = w.dir.join("queries.log");
    if let Ok(s) = std::fs::read_to_string(&log) {
        let s: String = s.lines().map(|l| m.message(l, "") + "\n").collect();
        std::fs::write(&log, s).map_err(text)?;
    }
    // what was proven, and how often it was tried
    let known = |n: &String| old.iter().position(|o| o.name == *n);
    if let Some(t) = w.kept::<BTreeMap<String, serde_json::Value>>("tries.json") {
        let new = |n: String| {
            let r = known(&n).and_then(|i| w.p.reports.iter().find(|r| r.region == old[i].region));
            r.map_or(n, |r| r.name.clone())
        };
        let t: BTreeMap<_, _> = t.into_iter().map(|(n, v)| (new(n), v)).collect();
        w.keep("tries.json", &t)?;
    }
    if let Some(p) = w.kept::<BTreeMap<String, serde_json::Value>>("proved.json") {
        let mut all = BTreeMap::new();
        for (id, v) in p {
            let real = m.undo(&id);
            all.insert(m.place(&real), v);
        }
        w.keep("proved.json", &all)?;
    }
    Ok(out)
}

/// What Claude Code may do in the work folder without asking, and what it must not read.
fn settings(w: &Work, books: &Path, db: &str) -> Res<String> {
    let abs = |p: &Path| {
        format!(
            "Read(//{}/**)",
            p.to_string_lossy()
                .replace('\\', "/")
                .trim_start_matches('/')
        )
    };
    let mut deny = vec![abs(books), abs(&w.private)];
    if !db.contains("://") && !db.starts_with("odbc:") {
        deny.push(format!(
            "Read(//{})",
            db.replace('\\', "/").trim_start_matches('/')
        ));
    }
    let v = serde_json::json!({"permissions": {
        "allow": ["Bash(engine ask:*)", "Bash(engine where:*)", "Bash(engine prove:*)", "Edit(reports/**)"],
        "deny": deny,
    }});
    serde_json::to_string_pretty(&v).map_err(text)
}

fn csv(raw: &Region, reg: &Reg, m: &mut Mask) -> String {
    let cell = |s: String| {
        if s.contains([',', '"', '\n']) {
            format!("\"{}\"", s.replace('"', "\"\"").replace('\n', " "))
        } else {
            s
        }
    };
    let am: Vec<bool> = reg
        .f
        .iter()
        .map(|f| m.factor.is_some() && f.is == Is::Number && amounts(&f.y))
        .collect();
    let mut out = String::from("at");
    for (f, a) in raw.fields.iter().zip(&am) {
        out += ",";
        out += &cell(format!("{}{}", f.heading, if *a { "*" } else { "" }));
    }
    out.push('\n');
    for i in 0..reg.n() {
        let row = &raw.rows[reg.rec[i]];
        let at = row
            .cells
            .iter()
            .find(|c| !c.at.is_empty())
            .map_or("", |c| c.at.as_str());
        out += &cell(at.to_string());
        for (c, a) in row.cells.iter().zip(&am) {
            out += ",";
            out += &cell(m.value(&c.value, *a));
        }
        out.push('\n');
    }
    out
}

fn samples(cells: &[&Value], most: usize, amount: bool, m: &mut Mask) -> String {
    let mut c: HashMap<Key, (usize, &Value)> = HashMap::new();
    cells
        .iter()
        .filter(|v| !v.is_blank())
        .for_each(|v| c.entry(key(v)).or_insert((0, v)).0 += 1);
    let mut v: Vec<(usize, &Value)> = c.into_values().collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then(cmp(a.1, b.1)));
    let all = v.len();
    let short_list = all <= 8;
    let mut out: Vec<String> = v
        .iter()
        .take(if short_list { 8 } else { most })
        .map(|(n, one)| {
            let s = short(&m.value(one, amount));
            if short_list && v[0].0 > 1 {
                format!("{s} ({n})")
            } else {
                s
            }
        })
        .collect();
    if !short_list {
        out.push("...".into());
    }
    out.join(", ")
}
fn range(cells: &[&Value], amount: bool, m: &mut Mask) -> Option<String> {
    let c = || cells.iter().copied().filter(|v| !v.is_blank());
    let all_dates = c().all(|v| v.as_date().is_some());
    let all_numbers = c().all(|v| !matches!(v, Value::Text(_)) && number(v).is_some());
    if !all_dates && !all_numbers {
        return None;
    }
    let (a, z) = (c().min_by(|a, b| cmp(a, b))?, c().max_by(|a, b| cmp(a, b))?);
    Some(format!("{} to {}", m.value(a, amount), m.value(z, amount)))
}

/// (table, column) and how it keeps yes and no, where that is not 1 and 0.
type YesNo = HashMap<(String, String), String>;
fn yes_no_columns(s: &mut dyn source::Source, db: &Database) -> YesNo {
    let mut out = HashMap::new();
    if s.dialect() != source::Dialect::Sqlite {
        return out;
    }
    let any = chrono::NaiveDate::from_ymd_opt(2000, 1, 1).unwrap();
    for t in &db.tables {
        for c in t.columns.iter().filter(|c| c.kind == Kind::Bool) {
            let from = hint::table(s.dialect(), &t.name);
            let how = hint::yes_no(s, &from, &c.name, (any, any));
            let mut v: Vec<&str> = how.values().map(String::as_str).collect();
            v.sort_by_key(|v| std::cmp::Reverse(*v));
            if v.iter().any(|v| !["0", "1"].contains(v)) {
                out.insert((t.name.clone(), c.name.clone()), v.join(" and "));
            }
        }
    }
    out
}
fn schema(db: &Database, left: &[String], kept: &YesNo, dates: &Dates, m: &mut Mask) -> String {
    let mut out = String::from("One line per column: name, type, KEY, share filled, different values, then all values with their count (up to 8) or the range or examples.\n");
    let mut empty = vec![];
    for t in &db.tables {
        if t.rows == 0 {
            empty.push(t.name.as_str());
            continue;
        }
        out += &format!("\n## {} ({} rows)\n", t.name, t.rows);
        for c in &t.columns {
            let cells: Vec<&Value> = c.cells.iter().collect();
            let full = cells.iter().filter(|v| !v.is_blank()).count();
            let distinct = cells
                .iter()
                .map(|v| key(v))
                .filter(|k| *k != BLANK)
                .collect::<HashSet<_>>()
                .len();
            let am = m.factor.is_some() && crate::mask::amount_column(c);
            let what = if full == 0 {
                "always empty".into()
            } else if distinct > 8 {
                range(&cells, am, m).unwrap_or_else(|| samples(&cells, 4, am, m))
            } else {
                samples(&cells, 4, am, m)
            };
            // CHAR columns: a comparison with the bare code fails in SQLite and PostgreSQL
            let pad = |v: &&&Value| matches!(v, Value::Text(t) if t.len() > 1 && t.ends_with(' '));
            let what = match cells.iter().filter(pad).count() * 10 > full.max(1) {
                true => format!("{what}; padded with blanks: compare trim({})", c.name),
                false => what,
            };
            let what = match kept.get(&(t.name.clone(), c.name.clone())) {
                Some(k) => format!("{what}; a statement has to write {k}"),
                None => what,
            };
            let what = match dates.get(&(t.name.clone(), c.name.clone())) {
                Some(e) => format!("{what}; its day is {e}"),
                None => what,
            };
            out += &format!(
                "{}{} | {}{} | {}% | {distinct} | {what}\n",
                c.name,
                if am { "*" } else { "" },
                if c.declared.is_empty() {
                    format!("{:?}", c.kind)
                } else {
                    c.declared.clone()
                },
                if c.primary_key { " KEY" } else { "" },
                full * 100 / t.rows.max(1),
            );
        }
    }
    if !db.declared_links.is_empty() {
        out += "\n# Links the database declares\n";
        for l in &db.declared_links {
            out += &format!(
                "{}({}) -> {}({})\n",
                l.from_table,
                l.from_columns.join(", "),
                l.to_table,
                l.to_columns.join(", ")
            );
        }
    }
    if !empty.is_empty() {
        out += &format!("\n# Empty tables\n{}\n", empty.join(", "));
    }
    if !left.is_empty() {
        out += &format!("\n# Not read, or only a part; `engine where` knows only the part that was read, `engine ask` sees all\n{}\n", left.join("\n"));
    }
    out
}

fn verdict_of(s: &Source) -> &'static str {
    match s {
        Source::Rule(_) => "sql",
        Source::RuleThenTyped(_) => "first",
        Source::Formula(_) => "formula",
        Source::Constant(_) => "constant",
        Source::RunningNumber { .. } => "running",
        Source::Blank => "blank",
        Source::Typed { .. } | Source::Unsure { .. } => "typed",
    }
}
/// The page about one report: every heading, what it holds, what the finder says, where its values occur.
#[allow(clippy::too_many_arguments)]
fn about(
    raw: &Region,
    reg: &Reg,
    r: &Report,
    f: Option<&Finding>,
    v: &Values,
    m: &mut Mask,
    all: usize,
) -> String {
    let mut out = format!(
        "# {}\n{}: {} lines to look at, {} kept aside",
        r.name,
        raw.id,
        reg.n(),
        all - reg.n()
    );
    if let Some(c) = r.cut {
        out += &format!(" (from {c} on)");
    }
    out += &format!(
        ". Report date: {}.\n",
        r.day
            .as_deref()
            .unwrap_or("none, so every fourth line is kept aside")
    );
    if let Some(f) = f {
        out += &format!(
            "Finder: {} of {} lines found, {} extra{}\n",
            f.score.rows_found,
            f.score.rows,
            f.score.rows_extra,
            if f.rowset.is_some() {
                "; its SELECT is the draft."
            } else {
                "; it does not know which lines the report has, so there is no draft SELECT."
            }
        );
    }
    for (i, h) in reg.f.iter().enumerate() {
        let own = &raw.fields[i];
        let cells: Vec<&Value> = h.y.iter().collect();
        let am = m.factor.is_some() && h.is == Is::Number && amounts(&h.y);
        out += &format!(
            "\n## {}{}\n",
            h.heading,
            if own.derived {
                "  (from the layout or the sheet name)".to_string()
            } else {
                format!(
                    "  (column {}{})",
                    own.letter,
                    match own.also.is_empty() {
                        true => String::new(),
                        false => format!("; elsewhere it is called {}", own.also.join(", ")),
                    }
                )
            }
        );
        out += &format!(
            "{:?}{}, {}% filled, {} different: {}\n",
            h.is,
            if h.is == Is::Number {
                format!(" with {} decimals", h.dec)
            } else {
                String::new()
            },
            h.filled * 100 / reg.n().max(1),
            h.distinct,
            range(&cells, am, m)
                .filter(|_| h.distinct > 8)
                .unwrap_or_else(|| samples(&cells, 5, am, m))
        );
        for n in &own.notes {
            out += &format!("Note: {}\n", m.text(n));
        }
        if let Some((t, share)) = &own.formula {
            out += &format!("Formula in {:.0}% of the cells: ={t}\n", share * 100.0);
        }
        if let Some(f) = f.map(|f| &f.fields[i]) {
            out += &format!(
                "Finder: {} ({:.2}). {}\n",
                verdict_of(&f.source),
                f.confidence,
                m.text(&f.explain)
            );
        }
        let want = of_field(reg, i, |_| true);
        // small whole numbers are everywhere
        let telling = h.is == Is::Text
            || h.y
                .iter()
                .filter_map(number)
                .any(|x| x.abs() >= 1000.0 || decimals(x) > 0);
        if want.len() >= 3
            && telling
            && !matches!(h.known, Some(Source::Formula(_)))
            && h.is != Is::Date
        {
            let hits: Vec<String> = v
                .find(&want)
                .into_iter()
                .filter(|x| x.1 * 10 >= want.len() * 3)
                .filter(|x| !crate::ask::whole(h) || x.0.keys.len() <= want.len() * 10)
                .take(4)
                .map(|(c, n, _)| format!("{}.{} {}%", c.table, c.column, n * 100 / want.len()))
                .collect();
            out += &format!(
                "Values also in: {}\n",
                if hits.is_empty() {
                    "no column".into()
                } else {
                    hits.join(", ")
                }
            );
        }
    }
    out
}

/// Few headings that tell the lines apart.
fn key_of(reg: &Reg, f: Option<&Finding>) -> Vec<usize> {
    let n = reg.n();
    let good: Vec<usize> = (0..reg.f.len())
        .filter(|i| {
            let from_db = f.is_none_or(|f| matches!(f.fields[*i].source, Source::Rule(_)));
            let h = &reg.f[*i];
            h.filled * 100 >= n * 95
                && from_db
                && h.distinct > 1
                && (h.is != Is::Number || h.dec == 0)
        })
        .collect();
    let apart = |k: &[usize]| {
        (0..n)
            .map(|l| k.iter().map(|i| reg.f[*i].keys[l]).collect::<Vec<_>>())
            .collect::<HashSet<_>>()
            .len()
    };
    let mut k: Vec<usize> = vec![];
    // a list per sheet: the day and the sheet
    let sheet = reg
        .raw
        .fields
        .iter()
        .position(|f| f.derived && f.heading == crate::join::SHEET);
    if let (Some(d), Some(s)) = (reg.day, sheet) {
        if apart(&[d, s]) * 100 >= n * 98 {
            return vec![d, s];
        }
    }
    if let Some(d) = reg.day.filter(|d| apart(&[*d]) * 100 >= n * 98) {
        return vec![d];
    }
    // a document number alone, else grow from the report date
    let one = good
        .iter()
        .filter(|i| Some(**i) != reg.day)
        .max_by_key(|i| (apart(&[**i]), std::cmp::Reverse(**i)));
    if let Some(i) = one.filter(|i| apart(&[**i]) * 100 >= n * 98) {
        return vec![*i];
    }
    k.extend(reg.day);
    while k.len() < 4 {
        let now = apart(&k);
        let best = good.iter().filter(|i| !k.contains(i)).map(|i| {
            let mut t = k.clone();
            t.push(*i);
            (apart(&t), std::cmp::Reverse(*i))
        });
        match best.max() {
            Some((a, i)) if a > now && now * 100 < n * 98 => k.push(i.0),
            _ => break,
        }
    }
    k
}
fn draft(
    reg: &Reg,
    r: &Report,
    f: Option<&Finding>,
    db: &Database,
    dialect: source::Dialect,
    piece: Option<&str>,
) -> (String, Option<String>) {
    let q = |s: &str| toml::Value::String(s.to_string()).to_string();
    let to = match dialect {
        source::Dialect::Sqlite => sql::Dialect::Sqlite,
        source::Dialect::SqlServer => sql::Dialect::SqlServer,
        source::Dialect::Postgres => sql::Dialect::Postgres,
        source::Dialect::MySql => sql::Dialect::MySql57,
    };
    let select = f
        .and_then(|f| sql::select_finding(db, f, to, &sql::Opts::default()))
        .and_then(|r| r.ok())
        .map(|q| {
            // one spelling of the two dates in every dialect
            let mut s = crate::def::plain(&q.sql);
            for (a, b) in [
                ("?1", ":from"),
                ("?2", ":to"),
                ("@P1", ":from"),
                ("@P2", ":to"),
                ("$1", ":from"),
                ("$2", ":to"),
            ] {
                s = s.replace(a, b);
            }
            if dialect == source::Dialect::Sqlite {
                // dates are texts there: one with a time comes after the bare day
                s = s.replace("<= :to\n", "<= :to || ' 24'\n");
            }
            s + "\n"
        });
    let key: Vec<String> = key_of(reg, f.filter(|_| select.is_some()))
        .iter()
        .map(|i| q(&reg.f[*i].heading))
        .collect();
    let mut t = String::new();
    if let Some(p) = piece {
        t += &format!(
            "# delete this line if it is a report after all\nskip = {}\n",
            q(p)
        );
    }
    if !r.more.is_empty() {
        t += &format!(
            "# One definition for {} lists of the workbooks: the same headings, {}.\n",
            r.more.len() + 1,
            match r.sheets {
                true => "a sheet for each; the heading Sheet says which, and the SELECT gives its name as a column",
                false => "other dates",
            }
        );
        for id in std::iter::once(&r.region).chain(&r.more) {
            t += &format!("#   {}\n", q(&id.replace(['\n', '\r'], " ")));
        }
    }
    t += &format!("key = [{}]\n", key.join(", "));
    if let Some(d) = r.day.as_ref().filter(|_| select.is_some()) {
        t += &format!(
            "# result column with the report date\nday = {}\n",
            q(if select.is_some() { "report date" } else { d })
        );
    } else if let Some(d) = &r.day {
        t += &format!("# result column with the report date\nday = {}\n", q(d));
    }
    t += "\n[columns]\n";
    for (i, h) in reg.f.iter().enumerate() {
        let v = f.map_or("open", |f| verdict_of(&f.fields[i].source));
        let sure = f.is_some_and(|f| {
            !matches!(
                f.fields[i].source,
                Source::Unsure { .. } | Source::Typed { .. }
            )
        });
        let v = if select.is_none() && matches!(v, "sql" | "first") {
            "open"
        } else {
            v
        };
        let what = match f.map(|f| &f.fields[i].source) {
            Some(Source::Constant(c)) => format!(
                "{{ is = \"constant\", value = {} }}",
                match c {
                    Value::Int(n) => n.to_string(),
                    Value::Num(n) => n.to_string(),
                    c => q(&show(c)),
                }
            ),
            Some(Source::RunningNumber { restart: Some(r) }) => {
                format!("{{ is = \"running\", restart = {} }}", q(r))
            }
            _ => q(v),
        };
        t += &format!(
            "{} = {}\n",
            q(&h.heading),
            if sure { what } else { q("open") }
        );
    }
    (t, select)
}

pub fn how() -> String {
    let me = std::env::current_exe().map_or("engine".into(), |p| p.display().to_string());
    format!(
        "\
Setting up a company with an AI analyst, on this PC. The app needs no AI afterwards.

1. Ask the client for: a login that can only read, the old workbooks, and a written yes if an AI may see
   the data. Without that yes use --mask, and tell them what masking does not hide (docs/ANALYST.md).

2. Copy the tables. Everything after this works on the copy, never on the client's server:
     {me} copy --db env:NAME
     {me} copy --db env:NAME --out copy.db --tables LIST.txt --books FOLDER --not 09:00-13:00
   The first line gives names and row counts only; choose from them with the client's IT. LIST.txt has one
   table in a line (--all takes every table), --not names the busy hours. Read copy.db.txt: it says what was
   left out. NAME is a variable with the address, mssql://user:password@server/database (postgres://,
   mysql://), so that no password stands on the command line. Clear it afterwards and close the VPN.
   Did the client give you a database file or a folder of CSV files? Then that is the copy.

3. Make the work folder, outside the folder of the workbooks:
     {me} open --db copy.db --books FOLDER --work WORK
   Add --mask for made-up names, --scale for amounts multiplied by a hidden number.

4. Let the analyst work. `engine` must be on the PATH: {me}
     cd WORK
     claude
     /setup-company

5. Check and hand over, yourself (this prints the final state and writes the file for the app):
     {me} prove --work WORK --out proven.json

Any other tool or a person can do step 4 as well: the method is in WORK/.claude/skills/setup-company/SKILL.md.
"
    )
}

struct Pages<'a> {
    w: &'a Work,
    raws: &'a [Region],
    /// The same without the dates kept aside.
    seen: &'a [Region],
    values: &'a Values,
    data: &'a Database,
    dates: &'a Dates,
    dialect: source::Dialect,
}
impl Pages<'_> {
    fn piece(&self, i: usize) -> Option<String> {
        if crate::prove::across(&self.raws[i]) {
            return Some(crate::prove::ACROSS.into());
        }
        let (j, why) = piece_of(self.raws, i)?;
        // a piece of a piece is a piece of the whole
        let j = piece_of(self.raws, j).map_or(j, |x| x.0);
        (i != j).then(|| {
            format!(
                "looks like part of list {}: {why}",
                self.w.p.reports[j].name
            )
        })
    }
    fn list(&self) -> String {
        let mut out = String::new();
        let lists = self.seen.iter().zip(self.raws).zip(&self.w.p.reports);
        for (i, ((raw, whole), r)) in lists.enumerate() {
            if let Some(p) = self.piece(i) {
                out += &format!(
                    "- {}: {} lines; {p}. Its draft leaves it out; look whether that is right\n",
                    r.name,
                    Reg::new(raw).n()
                );
                continue;
            }
            let (n, all) = (Reg::new(raw).n(), Reg::new(whole).n());
            out += &format!(
                "- {}: {n} lines, {} headings, {}; {} lines are kept aside{}\n",
                r.name,
                raw.fields.len(),
                match raw.layout {
                    _ if r.sheets => "the same list on several sheets",
                    Layout::List => "one list",
                    Layout::SheetPerPeriod => "a sheet per period",
                    Layout::Cross { .. } => "blocks side by side, written out as lines here",
                },
                all - n,
                r.cut.map_or(String::new(), |c| format!(" (from {c} on)"))
            );
        }
        out
    }
    fn index(&self, searching: bool, searched: bool) -> String {
        let p = &self.w.p;
        let mut out = format!("# {} reports to set up\n{}\n", p.reports.len(), self.list());
        if searching {
            out += "The automatic finder is still at work: its words and draft SELECTs are added to reports/ when it is done (then this line is gone). Files you have changed stay as they are. Start with the rows of the easiest report meanwhile.\n\n";
        } else if !searched {
            out += "The automatic finder was not used: the drafts are empty.\n\n";
        }
        out += &format!(
            "Database: {}. Tables: schema.md (`grep '^## ' schema.md` lists them).\n",
            match self.dialect {
                source::Dialect::Sqlite => "SQLite",
                source::Dialect::SqlServer => "SQL Server",
                source::Dialect::Postgres => "PostgreSQL",
                source::Dialect::MySql => "MySQL",
            }
        );
        out += match self.dialect {
            source::Dialect::Sqlite => "Dates are texts here, often with a time (`2026-06-01 00:00:00`), and :from and :to are `2026-06-01`: compare `date(x) BETWEEN :from AND :to`, or the last day is lost. `engine ask` shows a date without its time when that is 00:00.\n",
            _ => "Dates may carry a time: write `x >= :from AND x < :to + one day`, or the last day is lost.\n",
        };
        if !self.dates.is_empty() {
            let mut v: Vec<String> = (self.dates.iter())
                .map(|((t, c), e)| format!("{t}.{c}: `{e}`"))
                .collect();
            v.sort();
            let more = v.len().saturating_sub(30);
            v.truncate(30);
            out += &format!(
                "**Dates kept in another form**: the plain comparison finds nothing or the wrong days there. Write the expression in place of the column (`expression BETWEEN :from AND :to`, and as the result column too); it was made for the form this column has:\n- {}\n",
                v.join("\n- ")
            );
            if more > 0 {
                out += &format!("- and {more} more: `grep 'its day is' schema.md`\n");
            }
        }
        if p.mask {
            out += "Names and other personal text are masked: words that begin with X (`Xabeno`), and long numbers, are made up. Write them as you see them; the tools turn them back. Parts and lengths of a masked word mean nothing.\n";
        }
        if p.scale {
            out += "Columns marked * are amounts multiplied by one hidden number: ratios between two such columns hold, rounding does not show, and a fixed amount in a SELECT must not be copied from here. A column of whole numbers is not changed, so it does not add up with a marked one. `engine prove` compares the real amounts.\n";
        }
        out + "Each report: reports/NAME.md (headings, what was found), books/NAME.csv (its lines), reports/NAME.toml and .sql (yours to finish; checked by `engine prove NAME`).\n"
    }
    /// Writes the pages and drafts. `before`: the drafts of the first round; one that somebody has
    /// changed since stays, and so does one that was there already (empty in the answer).
    fn write(
        &self,
        found: Option<&[Finding]>,
        before: Option<&[String]>,
        searching: bool,
        m: &mut Mask,
    ) -> Res<Vec<String>> {
        let mut drafts = vec![];
        for (i, (raw, r)) in self.seen.iter().zip(&self.w.p.reports).enumerate() {
            let f = found.map(|f| &f[i]);
            let all = Reg::new(&self.raws[i]).n();
            let reg = Reg::new(raw);
            self.w
                .write(&format!("books/{}.csv", r.name), &csv(raw, &reg, m))?;
            self.w.write(
                &format!("reports/{}.md", r.name),
                &about(raw, &reg, r, f, self.values, m, all),
            )?;
            let (toml, select) = (
                format!("reports/{}.toml", r.name),
                format!("reports/{}.sql", r.name),
            );
            let now = std::fs::read_to_string(self.w.dir.join(&toml)).ok();
            let ours = match (&now, before) {
                (None, _) => true,
                (Some(n), Some(b)) => *n == b[i] && !self.w.dir.join(&select).exists(),
                _ => false,
            };
            drafts.push(String::new());
            if ours {
                let piece = self.piece(i);
                let (t, sql) = draft(&reg, r, f, self.data, self.dialect, piece.as_deref());
                let t = m.text_in_quotes(&t);
                self.w.write(&toml, &t)?;
                if let Some(q) = sql {
                    self.w.write(&select, &m.sql(&q))?;
                }
                drafts[i] = t;
            }
        }
        self.w
            .write("index.md", &self.index(searching, found.is_some()))?;
        Ok(drafts)
    }
}
