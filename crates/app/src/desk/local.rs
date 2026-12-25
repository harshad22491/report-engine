//! The data side when the whole database is in memory: files, exports, and the page in the browser.
use super::{Engine, FillDay, Filled, Made, NoFile, When};
use model::*;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Default)]
pub struct Local {
    pub db: Arc<Database>,
    pub regions: BTreeMap<String, Arc<Region>>,
    /// The workbooks as staff left them, by file name.
    pub books: BTreeMap<String, Arc<Vec<u8>>>,
}
pub fn rows_in_memory(
    db: &Database,
    rule: &RowRule,
    exprs: &[Expr],
    when: &When,
) -> Result<Vec<Made>, String> {
    let (Some(from), Some(to)) = (when.dates.first(), when.dates.last()) else {
        return Ok(vec![]);
    };
    let opts = eval::Opts {
        weekly_off: when.days_off.clone(),
        holidays: vec![],
        dates: Some(when.dates.clone()),
    };
    let period = Period {
        from: *from,
        to: *to,
    };
    let rows = eval::rows(db, rule, exprs, period, &opts)?;
    Ok(rows
        .into_iter()
        .map(|r| Made {
            // Without a date rule every row is there on every date.
            day: rule.day.as_ref().map(|_| r.date),
            cells: r.values,
        })
        .collect())
}
impl Engine for Local {
    fn rows(&mut self, rule: &RowRule, exprs: &[Expr], when: &When) -> Result<Vec<Made>, String> {
        rows_in_memory(&self.db, rule, exprs, when)
    }
    fn region(&mut self, id: &str) -> Result<Arc<Region>, String> {
        self.regions
            .get(id)
            .cloned()
            .ok_or_else(|| "The workbook of this report is no longer here.".into())
    }
    fn fill(&mut self, id: &str, days: &[FillDay]) -> Result<Filled, NoFile> {
        let region = self.region(id)?;
        let book = self
            .books
            .get(&region.workbook)
            .ok_or("The workbook of this report is no longer here.")?;
        fill_book(&region, book, days)
    }
}
/// The company's own workbook with the new rows in place. What was in it stays.
/// Every workbook the product hands over is made here, and read back here before anybody gets it.
pub fn fill_book(region: &Region, old: &[u8], days: &[FillDay]) -> Result<Filled, NoFile> {
    let new: Vec<Record> = days
        .iter()
        .flat_map(|d| &d.rows)
        .map(|r| Record {
            cells: r
                .iter()
                .map(|v| Cell {
                    value: v.clone().unwrap_or_default(),
                    ..Cell::default()
                })
                .collect(),
        })
        .collect();
    let (bytes, mut notes) = book::write_with_notes(old, region, &new, &book::Options::default())?;
    let found = check::check(old, &bytes, region, &new);
    if !found.faults.is_empty() {
        return Err(NoFile::Stopped(found.faults));
    }
    notes.extend(found.unsure.iter().map(|u| format!("Not checked: {u}.")));
    let name = std::path::Path::new(&region.workbook);
    let part =
        |x: Option<&std::ffi::OsStr>| x.map_or(String::new(), |x| x.to_string_lossy().into_owned());
    let day = days.last().map_or(String::new(), |d| format!(" {}", d.day));
    Ok(Filled {
        name: format!("{}{day}.{}", part(name.file_stem()), part(name.extension())),
        bytes,
        notes,
        unsure: found.unsure,
    })
}
