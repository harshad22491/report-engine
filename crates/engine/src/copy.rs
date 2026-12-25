//! `engine copy`: a copy of a server in one SQLite file, on which definitions are written. First only names.
use crate::{arg, day, need, Res};
use source::keep::{self, Gentle, Want};
use source::Source;
use std::cell::Cell;
use std::path::Path;
use std::time::Instant;

pub const HELP: &str = "\
engine copy --db PLACE                         a server's tables, columns and row counts; no row is read
engine copy --db PLACE --out FILE.db --all     copy it into one file, to write definitions on
     or --table T (again and again), or --tables LIST.txt with one name in a line
     big tables: --months 24, or --from DATE, or --books DIR to begin where the old workbooks begin
     limits: --rows 2000000 of a table  --gb 4 in all  --seconds 60 for a question  --pause 0.5 after one
     --not 09:00-13:00 (again and again): hours in which nothing is asked
     --whole T: read a big table from end to end  --leave T.COLUMN: leave a column out
     Passwords are never read. Stopped? The same command goes on where it was; on a finished copy it adds tables.
engine copy --db tally://PC:9000               the companies that are open in Tally; no voucher is read
engine copy --db \"tally://PC:9000/Company\" --out FILE.db    all its books; again: only what changed since
     --from DATE: from this day on, with the balances of that day  --anew: read everything again";

const VALUES: [&str; 14] = [
    "--db",
    "--out",
    "--table",
    "--tables",
    "--months",
    "--from",
    "--books",
    "--rows",
    "--gb",
    "--seconds",
    "--pause",
    "--not",
    "--whole",
    "--leave",
];
fn every(a: &[String], name: &str) -> Vec<String> {
    let at = (0..a.len()).filter(|i| a[*i] == name);
    at.filter_map(|i| a.get(i + 1)).cloned().collect()
}
fn number<T: std::str::FromStr>(a: &[String], name: &str, or: T) -> Res<T> {
    arg(a, name).map_or(Ok(or), |v| {
        v.parse().map_err(|_| format!("{name}: {v} is no number"))
    })
}
fn hours(s: &str) -> Res<(chrono::NaiveTime, chrono::NaiveTime)> {
    let time = |t: &str| chrono::NaiveTime::parse_from_str(t.trim(), "%H:%M").ok();
    s.split_once('-')
        .and_then(|(a, z)| Some((time(a)?, time(z)?)))
        .filter(|(a, z)| a != z)
        .ok_or(format!("--not: {s} is not like 09:00-13:00"))
}
/// The wish as typed; an unknown word is an error, so that a slip never reads more than was meant.
fn want(a: &[String]) -> Res<Want> {
    let mut i = 1;
    while i < a.len() {
        match a[i].as_str() {
            "--all" => i += 1,
            x if VALUES.contains(&x) => {
                let v = a.get(i + 1).filter(|v| !v.starts_with("--"));
                v.ok_or(format!("{x} needs a value"))?;
                i += 2;
            }
            x => return Err(format!("{x} is not known here\n\n{HELP}")),
        }
    }
    let today = chrono::Local::now().date_naive();
    let mut from = keep::months_back(today, number(a, "--months", 24)?);
    if let Some(dir) = arg(a, "--books") {
        let h = source::plan::Hints::from_regions(&crate::load_books(&dir)?);
        from = h
            .from
            .ok_or(format!("{dir}: no dates were found in these workbooks"))?;
        eprintln!("The workbooks begin on {from}.");
    }
    if let Some(d) = arg(a, "--from") {
        from = day(&d)?;
    }
    let mut tables = every(a, "--table");
    if let Some(f) = arg(a, "--tables") {
        let text = std::fs::read_to_string(&f).map_err(|e| format!("{f}: {e}"))?;
        let lines = text.lines().map(str::trim);
        tables.extend(
            lines
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(String::from),
        );
        if tables.is_empty() {
            return Err(format!("{f} names no table"));
        }
    }
    let d = Want::default();
    let gb: f64 = number(a, "--gb", 4.0)?;
    let pause: f64 = number(a, "--pause", d.pause)?;
    if !(gb > 0.0 && gb < 1e6 && (0.0..=3600.0).contains(&pause)) {
        return Err("--gb must be over 0, and --pause from 0 to 3600".into());
    }
    Ok(Want {
        tables,
        leave: every(a, "--leave"),
        whole: every(a, "--whole"),
        from,
        today,
        rows: number(a, "--rows", d.rows)?,
        bytes: (gb * (1u64 << 30) as f64) as u64,
        seconds: number(a, "--seconds", d.seconds)?,
        pause,
        hours: every(a, "--not")
            .iter()
            .map(|h| hours(h))
            .collect::<Res<_>>()?,
    })
}

/// Tally has no tables to choose from and no server that could be spared: all books come, once, and then only
/// what changed. What was read is kept beside the copy.
fn tally(a: &[String], place: &str) -> Res<()> {
    let mut i = 1;
    while i < a.len() {
        i += match a[i].as_str() {
            "--all" | "--anew" => 1,
            "--db" | "--out" | "--from" => 2,
            x => return Err(format!("{x} is not for Tally\n\n{HELP}")),
        };
    }
    let mut at = source::Address::parse(place).map_err(|e| e.to_string())?;
    if let Some(d) = arg(a, "--from") {
        at.options.insert("from".into(), day(&d)?.to_string());
    }
    let date = |d: Option<chrono::NaiveDate>| d.map_or("?".into(), |d| d.to_string());
    let Some(out) = arg(a, "--out") else {
        let open = source::tally::companies(&at).map_err(|e| e.to_string())?;
        for c in &open {
            println!(
                "{}\tbooks from {}\tlast voucher {}",
                c.name,
                date(c.books_from),
                date(c.last_voucher)
            );
        }
        println!(
            "\n{} companies are open in Tally. No voucher was read.",
            open.len()
        );
        return Ok(());
    };
    let out = Path::new(&out);
    let (kept, half) = (keep::beside(out, ".tally"), keep::beside(out, ".part"));
    let _ = std::fs::remove_file(&half);
    let t = Instant::now();
    let mut tell = |s: &str| {
        if s.contains(": ") || !s.contains("Tally") {
            eprintln!("{:>6.0} s  {s}", t.elapsed().as_secs_f64());
        }
        true
    };
    let anew = a.iter().any(|x| x == "--anew");
    let c = source::tally::copy(&at, &kept, &half, anew, &mut tell)
        .map_err(|e| format!("{e}\nWhat was read is kept; the same command goes on from there."))?;
    std::fs::rename(&half, out).map_err(|e| format!("{}: {e}", out.display()))?;
    match c.all {
        true => println!("{}: all {} vouchers read, {:.0} s.", c.company, c.vouchers, c.seconds),
        false => println!(
            "{}: {} vouchers. Since the last time {} new, {} altered, {} deleted, and {} ledgers, items or other masters changed; {:.0} s.",
            c.company, c.vouchers, c.new, c.altered, c.gone, c.masters, c.seconds
        ),
    }
    println!("Written to {}. What Tally gave is kept in {}, so that next time only what changed is read. Both hold the client's data: keep them on this computer, and delete them when the work is done.", out.display(), kept.display());
    Ok(())
}

pub fn copy(a: &[String]) -> Res<()> {
    let place = need(a, "--db")?;
    if place.trim().to_lowercase().starts_with("tally://") {
        return tally(a, place.trim());
    }
    let mut want = want(a)?;
    if !place.contains("://") && !place.starts_with("odbc:") {
        // a file or folder on this computer: nobody to be spared, and nothing to be left out
        if !["--from", "--months", "--books"]
            .iter()
            .any(|x| arg(a, x).is_some())
        {
            want.from = Want::default().from;
        }
        if arg(a, "--pause").is_none() {
            want.pause = 0.0;
        }
    }
    let all = a.iter().any(|x| x == "--all");
    let open = || source::open(&place);
    let clock = || chrono::Local::now().time();
    let say = |s: &str| eprintln!("{s}");
    let mut s = Gentle::new(&open, &clock, &say, &want).map_err(|e| e.to_string())?;
    eprintln!("Connected to {}.", s.describe());
    if let Some(n) = s.notice() {
        eprintln!("NOTE: {n}");
    }
    if matches!(s.access(), Ok(source::Access::CanWrite)) {
        eprintln!("NOTE: this login could also change data. Only reading is done here, but ask for a login that can only read.");
    }
    if want.tables.is_empty() && !all {
        if arg(a, "--out").is_some() {
            return Err("which tables? --table NAME, --tables LIST.txt or --all; without --out this command lists them".into());
        }
        return names(&mut s);
    }
    if all && !want.tables.is_empty() {
        return Err("either --all or chosen tables".into());
    }
    let out = need(a, "--out")?;
    let last = Cell::new(None::<Instant>);
    let mut before = String::new();
    let mut tell = |p: &source::plan::Progress| {
        // one line for each table, and one now and then
        let table = p.doing.split(['(', ',']).next().unwrap_or("");
        let table = table
            .split(" back from ")
            .next()
            .unwrap_or(table)
            .to_string();
        if table != before || last.get().is_none_or(|t| t.elapsed().as_secs() >= 10) {
            eprintln!(
                "{:>6.0} s  {} of {} tables, {} rows, {} MB: {}",
                p.seconds,
                p.done,
                p.of,
                p.rows,
                p.bytes >> 20,
                p.doing
            );
            last.set(Some(Instant::now()));
            before = table;
        }
        true
    };
    let r = keep::keep(&mut s, Path::new(&out), &want, &mut tell);
    let held = r.map_err(|e| match e {
        source::Error::Unknown(_) | source::Error::Refused(_) => e.to_string(),
        e => format!(
            "{e}\nWhat was read is kept in {out}.part; the same command goes on from there."
        ),
    })?;
    let text = keep::told(&held);
    source::lite::write(&keep::beside(Path::new(&out), ".txt"), &text)
        .map_err(|e| e.to_string())?;
    println!("{text}\nWritten to {out}, and this text to {out}.txt. The file holds the client's data: keep it on this computer, and delete it when the work is done.");
    Ok(())
}

fn names(s: &mut Gentle) -> Res<()> {
    let cat = s.catalog().map_err(|e| e.to_string())?;
    let mut rows = 0;
    for t in &cat.tables {
        let count = match (t.rows, t.view) {
            (_, true) => "view".into(),
            (Some(n), _) => {
                rows += n;
                n.to_string()
            }
            _ => "?".into(),
        };
        let mb = t
            .bytes
            .map_or(String::new(), |b| format!("{} MB", b.div_ceil(1 << 20)));
        let c = t.columns.iter().map(|c| {
            let key = if c.primary_key { " key" } else { "" };
            format!("{} {}{key}", c.name, c.declared)
        });
        println!(
            "{}\t{count}\t{mb}\t{}",
            t.name,
            c.collect::<Vec<_>>().join(", ")
        );
    }
    let views = cat.tables.iter().filter(|t| t.view).count();
    let empty = cat.tables.iter().filter(|t| t.rows == Some(0)).count();
    println!(
        "\n{} tables ({empty} empty) and {views} views, about {rows} rows as the server counts them. No row was read.",
        cat.tables.len() - views
    );
    if !s.secret.is_empty() {
        println!(
            "Never read, because they hold passwords: {}",
            s.secret.join(", ")
        );
    }
    Ok(())
}
