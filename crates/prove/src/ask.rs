//! Questions of the analyst: one guarded SELECT, and which columns hold a value. Short answers.
use crate::hint;
use crate::mask::{amount_column, Mask};
use crate::values::{of_field, Values};
use crate::work::{aside, Work};
use crate::{bare, text, Args, Res};
use chrono::NaiveDate;
use find::cell::{clean, key, Key, BLANK};
use find::reg::Reg;
use model::Value;
use std::collections::HashMap;
use std::io::Write;

/// Longest text shown in one cell of an answer.
const WIDE: usize = 60;
/// Most rows of one answer.
const MOST: usize = 5000;

pub fn short(s: &str) -> String {
    let s = s.replace(['\t', '\n', '\r'], " ");
    match s.char_indices().nth(WIDE) {
        Some((i, _)) => format!("{}...", &s[..i]),
        None => s,
    }
}
/// The text of a statement goes to `queries.log` in the work folder, never what it answered.
pub fn log(w: &Work, what: &str, sql: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(w.dir.join("queries.log"))
    {
        let _ = writeln!(
            f,
            "{what}\t{}",
            sql.split_whitespace().collect::<Vec<_>>().join(" ")
        );
    }
}
pub fn mask_of(w: &Work) -> Mask {
    Mask::load(&w.p, std::fs::read(w.private.join("words.json")).ok())
}
pub fn save_mask(w: &Work, m: &mut Mask) -> Res<()> {
    match m.save() {
        Some(b) => std::fs::write(w.private.join("words.json"), b).map_err(text),
        None => Ok(()),
    }
}
/// What went wrong and, where a word of help saves a round, the help.
/// `real`: the statement as the database got it, which some of them repeat.
pub fn problem(e: &source::Error, m: &mut Mask, sql: &str, real: &str) -> String {
    if m.on {
        // addresses, names of users and of files
        let what = match e {
            source::Error::Open(_) => "the database could not be opened",
            source::Error::Login(_) => "the database did not let us in",
            source::Error::Certificate(_) | source::Error::OldEncryption(_) => {
                "no safe connection to the database"
            }
            source::Error::Locked(_) => "the data is in use by somebody else",
            _ => "",
        };
        if !what.is_empty() {
            return format!("{what}. More is not said in a masked folder; the person who opened it can try `engine inspect --db PLACE`.");
        }
    }
    let s = match real.trim().is_empty() {
        true => e.to_string(),
        false => e
            .to_string()
            .replace(real, sql)
            .replace(real.trim(), sql.trim()),
    };
    let s = m.message(&s, sql);
    let hint = match e {
        source::Error::Refused(w) if w.contains("the word") => {
            " Put names of tables and columns in quotes."
        }
        source::Error::Timeout(_) => " Join a grouped child table instead of a subquery per line; write AS MATERIALIZED at a CTE that is used more than once (SQLite, PostgreSQL); filter by date before joining.",
        _ => "",
    };
    format!("{s}{hint}")
}
fn day(a: &Args, n: &str) -> Res<Option<NaiveDate>> {
    a.get(n)
        .map(|d| {
            d.parse()
                .map_err(|_| format!("--{n}: {d} is no date like 2026-10-31"))
        })
        .transpose()
}

pub fn ask(a: &[String]) -> Res<()> {
    let a = Args::new(a, &[])?;
    a.only(&["work", "rows", "from", "to"])?;
    let sql = crate::def::plain(&a.words.join(" "));
    if sql.trim().is_empty() {
        return Err("which SELECT?".into());
    }
    let w = Work::find(a.get("work"))?;
    let rows: usize = a
        .get("rows")
        .map_or(Ok(40), str::parse)
        .map_err(|_| "--rows needs a number")?;
    let mut m = mask_of(&w);
    log(&w, "ask", &sql);
    m.allow(&sql, true)?;
    let mut s = source::open(&w.p.db).map_err(|e| problem(&e, &mut m, "", ""))?;
    *s.limits() = source::Limits {
        rows: rows.clamp(1, MOST),
        bytes: 8 << 20,
        seconds: 60,
        lock_seconds: 5,
    };
    let from = day(&a, "from")?;
    let to = day(&a, "to")?.or(from);
    if from.is_none()
        && [":from", "@from", "$1", ":to"]
            .iter()
            .any(|x| sql.contains(x))
    {
        return Err("the statement has dates in it: add --from 2026-10-01 --to 2026-10-31".into());
    }
    let far = NaiveDate::from_ymd_opt(2000, 1, 1).unwrap();
    let from = from.unwrap_or(far);
    let real = m.undo_sql(&sql);
    let r = s
        .select(&real, from, to.unwrap_or(from))
        .map_err(|e| problem(&e, &mut m, &sql, &real))?;
    let scaled: Vec<bool> = r
        .table
        .columns
        .iter()
        .map(|c| m.factor.is_some() && amount_column(c))
        .collect();
    let head: Vec<String> = r
        .table
        .columns
        .iter()
        .zip(&scaled)
        .enumerate()
        .map(|(i, (c, s))| {
            let name = column_name(&c.name, i, &sql, &m);
            format!("{name}{}", if *s { "*" } else { "" })
        })
        .collect();
    println!("{}", head.join("\t"));
    // yes and no as a statement has to write them
    let yes_no: Vec<HashMap<bool, String>> = r
        .table
        .columns
        .iter()
        .map(
            |c| match c.cells.iter().any(|v| matches!(v, Value::Bool(_))) {
                true => {
                    let whole = format!("({})", real.trim().trim_end_matches(';'));
                    hint::yes_no(s.as_mut(), &whole, &c.name, (from, to.unwrap_or(from)))
                }
                false => HashMap::new(),
            },
        )
        .collect();
    for i in 0..r.table.rows {
        let line: Vec<String> = r
            .table
            .columns
            .iter()
            .zip(scaled.iter().zip(&yes_no))
            .map(|(c, (s, yes_no))| match &c.cells[i] {
                Value::Null => "NULL".into(),
                Value::Bool(b) if yes_no.contains_key(b) => yes_no[b].clone(),
                v => short(&m.value(v, *s)),
            })
            .collect();
        println!("{}", line.join("\t"));
    }
    if m.cut() {
        println!("(This statement takes masked words apart: single letters of the answer are blotted out, `?`, and other words made up. Ask for whole values.)");
    }
    let cut = match r.cut {
        Some(_) if r.table.rows >= MOST => format!(
            "CUT at {MOST} rows, the most one answer has; there are more: count or group in the SELECT"
        ),
        Some(_) if r.table.rows < rows.min(MOST) => format!(
            "CUT after {} rows, the answer is too long; there are more: ask for fewer columns",
            r.table.rows
        ),
        Some(_) => format!(
            "CUT: the first {} rows only, there are more (--rows N, at most {MOST})",
            r.table.rows
        ),
        None => format!("{} rows", r.table.rows),
    };
    println!("({cut}, {:.1} s)", r.seconds);
    if r.table.rows == 0 {
        let bytes = std::fs::read(w.private.join("values.bin")).ok();
        let values = bytes.and_then(|b| Values::load(&b).ok());
        let why = values.map(|v| hint::nothing_found(s.as_mut(), &v, &real, &sql));
        match why.filter(|w| !w.is_empty()) {
            Some(w) => println!("Nothing found. {}", w.join("\n  ")),
            None if sql.contains('\'') => println!("Nothing found. Texts can be padded with spaces (compare trim(x)), and dates can have a time in them."),
            None => {}
        }
    }
    save_mask(&w, &mut m)
}

/// A result column without a name is called by its expression, in which the real words stand.
pub fn column_name(name: &str, i: usize, shown: &str, m: &Mask) -> String {
    match !m.on
        || shown.to_lowercase().contains(&name.to_lowercase())
        || !name.contains(['\'', '('])
    {
        true => name.to_string(),
        false => format!("column {}", i + 1),
    }
}
/// What somebody types on a command line, as the values it may mean.
fn typed(s: &str, m: &Mask) -> Vec<Value> {
    let real = m.undo(s);
    let mut v = vec![clean(&Value::text(&real))];
    if let Some(d) = find::cell::text_date(&real, false) {
        v = vec![Value::Date(d)];
    }
    if let (Some(f), Some(x)) = (m.factor, find::cell::text_number(&real)) {
        // an amount as it was shown
        for d in [2, 3] {
            v.push(Value::Num(find::cell::round(x / f, d)));
        }
    }
    v
}
/// Pieces of a text, longest first: whole words left out at either end.
fn pieces(s: &str) -> Vec<String> {
    let cuts: Vec<(usize, char)> = s
        .char_indices()
        .filter(|(_, c)| !c.is_alphanumeric() && *c != '.')
        .collect();
    let mut starts = vec![0];
    let mut ends = vec![s.len()];
    for (i, c) in cuts.iter().take(12) {
        ends.push(*i);
        starts.push(i + c.len_utf8());
    }
    let mut out: Vec<String> = vec![];
    for a in &starts {
        for z in &ends {
            if z > a {
                let p = s[*a..*z].trim();
                if p.chars().count() >= 2 && p.len() < s.trim().len() {
                    out.push(p.to_string());
                }
            }
        }
    }
    out.sort_by_key(|p| std::cmp::Reverse(p.len()));
    out.dedup();
    out
}
/// Only whole numbers, which any running number holds by chance.
pub fn whole(f: &find::reg::Fld) -> bool {
    f.is == find::reg::Is::Number && f.dec == 0
}
fn table(v: &Values, want: &[Key], of: usize, widest: usize, most: usize) -> Vec<String> {
    let mut hits = v.find(want);
    hits.retain(|h| h.0.keys.len() <= widest);
    let best = hits.first().map_or(0, |h| h.1);
    let near: Vec<_> = hits.iter().filter(|h| h.1 * 2 >= best).collect();
    let mut out: Vec<String> = near
        .iter()
        .take(most)
        .map(|(c, n, rows)| {
            format!(
                "  {}.{}  {n} of {of} values, in {rows} of {} rows ({} different there)",
                c.table,
                c.column,
                c.rows,
                c.keys.len()
            )
        })
        .collect();
    if near.len() > most {
        out.push(format!("  and {} more columns", near.len() - most));
    }
    out
}

pub fn find_values(a: &[String]) -> Res<()> {
    let a = Args::new(a, &[])?;
    a.only(&["work", "heading", "report"])?;
    let w = Work::find(a.get("work"))?;
    let bytes = std::fs::read(w.private.join("values.bin"))
        .map_err(|_| "there is no value index; run `engine open` again")?;
    let v = Values::load(&bytes)?;
    let mut m = mask_of(&w);
    if let Some(h) = a.get("heading") {
        let r = w.report(a.get("report").ok_or("--heading needs --report NAME too")?)?;
        let regions = w.regions()?;
        let raw = m.region(&r.whole(&regions)?);
        let r = &r.told(&mut m);
        let mut reg = Reg::new(&raw);
        let hidden = aside(&mut reg, r);
        let f = reg
            .f
            .iter()
            .position(|f| bare(&f.heading) == bare(h))
            .ok_or(format!("{} has no heading \"{h}\"", r.name))?;
        let want = of_field(&reg, f, |i| !hidden[i]);
        println!("{} different values under {}", want.len(), reg.f[f].heading);
        let small = whole(&reg.f[f]);
        if small {
            println!("  (whole numbers: columns with many more values, such as running numbers, are left out)");
        }
        let t = table(
            &v,
            &want,
            want.len(),
            if small { want.len() * 10 } else { usize::MAX },
            15,
        );
        println!(
            "{}",
            if t.is_empty() {
                "  no column holds any of them".into()
            } else {
                t.join("\n")
            }
        );
        return Ok(());
    }
    if a.words.is_empty() {
        return Err("which value?".into());
    }
    // the same words whether somebody is called so or not
    if let Some(x) = a.words.iter().find(|x| m.strange(x, false)) {
        return Err(format!("\"{x}\" is no word this folder shows. The folder is masked: ask for made-up words, as the tools write them"));
    }
    let mut want = vec![];
    for x in &a.words {
        let keys: Vec<Key> = typed(x, &m)
            .iter()
            .map(key)
            .filter(|k| *k != BLANK)
            .collect();
        let hit = keys.iter().find(|k| !v.find(&[**k]).is_empty());
        want.push(hit.or(keys.first()).copied().unwrap_or(BLANK));
    }
    let t = table(&v, &want, want.len(), usize::MAX, 15);
    if !t.is_empty() {
        println!("{}", t.join("\n"));
        return Ok(());
    }
    println!("  no column holds it");
    for x in &a.words {
        let mut told = 0;
        for p in pieces(&m.undo(x)) {
            let t = table(&v, &[key(&Value::text(&p))], 1, usize::MAX, 4);
            if !t.is_empty() {
                let p = m.text(&p);
                println!("  but the piece \"{p}\":\n{}", t.join("\n"));
                told += 1;
                if told == 3 {
                    break;
                }
            }
        }
    }
    save_mask(&w, &mut m)
}
