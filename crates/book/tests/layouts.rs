//! Makes workbooks with the Python generator in `tests/make` and measures reader and writer on them.
//! Nothing is kept: the books go to the build folder. Without python3 and openpyxl the tests do nothing.
use std::path::{Path, PathBuf};
use std::process::Command;

fn programs() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.ancestors().nth(2).unwrap().join("examples")
}
fn python(script: &str, args: &[&str]) -> Option<String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/make");
    let out = Command::new("python3")
        .arg("-B")
        .arg(dir.join(script))
        .args(args)
        .current_dir(&dir)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let bad = String::from_utf8_lossy(&out.stderr);
    if bad.contains("No module named 'openpyxl'") {
        return None;
    }
    assert!(out.status.success(), "{script}: {text}{bad}");
    Some(text)
}
fn books(set: &str, args: &[&str]) -> Option<String> {
    let to = Path::new(env!("CARGO_TARGET_TMPDIR")).join(set);
    let _ = std::fs::remove_dir_all(&to);
    let to = to.to_string_lossy().into_owned();
    let mut all = vec![to.as_str()];
    all.extend(args);
    let script = match set {
        "made" => "make.py",
        "blocks" => "blocks.py",
        "months" => "months.py",
        "ditto" => "ditto.py",
        "across" => "across.py",
        _ => "nasty.py",
    };
    python(script, &all)?;
    Some(to)
}
fn check(set: &str, args: &[&str]) {
    let Some(folder) = books(set, args) else {
        return eprintln!("skipped: python3 with openpyxl is needed");
    };
    let programs = programs();
    let regions = programs.join("regions").to_string_lossy().into_owned();
    let read = python("score.py", &[&folder, &regions, "-v"]).unwrap();
    assert!(
        read.contains("regions") && read.matches("100.0%").count() == 2,
        "{read}"
    );
    let to = format!("{folder}-filled");
    let filled = python(
        "fill.py",
        &[&folder, &programs.to_string_lossy(), &to, "--nocalc", "-v"],
    )
    .unwrap();
    assert!(
        filled.contains("right") && !filled.lines().any(|l| l.starts_with("wrong")),
        "{filled}"
    );
}
#[test]
fn common_layouts() {
    check("made", &[]);
}
#[test]
fn nasty_layouts() {
    check("nasty", &["20", "1"]);
}
/// Lists cut in blocks, headings that change over the months, day headings typed wrong.
#[test]
fn lists_in_blocks() {
    check("blocks", &["10", "1"]);
}
/// Month sheets with merged titles and totals, counts, rules, print areas, hidden rows, a list beside.
#[test]
fn dressed_month_sheets() {
    check("months", &["10", "1"]);
}
/// Marks that stand for the value above.
#[test]
fn ditto_marks() {
    check("ditto", &["10", "1"]);
}
/// Days, machines, people or houses across the sheet, one block each, and month sheets that differ in that.
#[test]
fn across_the_sheet() {
    check("across", &["10", "1"]);
}
/// Three periods written one after the other, each into the book the write before gave: a total after each month, week
/// or day inside one sheet, and month sheets with a hidden column that is nearly empty.
#[test]
fn period_after_period() {
    let to = Path::new(env!("CARGO_TARGET_TMPDIR")).join("chain");
    let _ = std::fs::remove_dir_all(&to);
    let programs = programs().to_string_lossy().into_owned();
    let said = python("chain.py", &[&to.to_string_lossy(), &programs, "15", "1"]);
    assert!(said.is_none_or(|t| t.contains("right")));
}
/// Everything on one workbook: charts, pictures, rules, names, tables. Needs LibreOffice as well.
#[test]
#[ignore = "starts LibreOffice"]
fn everything_else_survives() {
    let to = Path::new(env!("CARGO_TARGET_TMPDIR")).join("keep");
    let text = python(
        "keep.py",
        &[&programs().to_string_lossy(), &to.to_string_lossy()],
    );
    assert!(text.is_none_or(|t| !t.contains("WRONG")));
}
