//! The data side when the whole database is in memory: files, exports, and the page in the browser.
use super::{Engine, FillDay, Filled, Made, When};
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
    fn fill(&mut self, id: &str, days: &[FillDay]) -> Result<Filled, String> {
        let region = self.region(id)?;
        let book = self
            .books
            .get(&region.workbook)
            .ok_or("The workbook of this report is no longer here.")?;
        fill_book(&region, book, days)
    }
}
pub fn fill_book(_region: &Region, _book: &[u8], _days: &[FillDay]) -> Result<Filled, String> {
    Err("Filling the workbook is not built yet.".into())
}
