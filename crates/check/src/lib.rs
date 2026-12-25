//! Reads a finished workbook back and compares it with the workbook before and the lines that were meant.
//! It knows nothing of how the file was written: what is right is learned from the old workbook itself.
mod align;
mod lines;
mod read;
mod refs;
mod same;
mod totals;
use align::Shift;
use lines::{Face, Plan};
use model::{Record, Region};
use read::{Grid, Workbook};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The file cannot be read back.
    File,
    /// A line that was meant is missing, or one that nobody meant is there.
    Line,
    /// A value is missing, or not under its heading.
    Value,
    /// A line stands on the wrong sheet or in the wrong block.
    Place,
    /// Something that stood there before is different.
    Changed,
    Hidden,
    Total,
    Formula,
}
impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::File => "file",
            Kind::Line => "line",
            Kind::Value => "value",
            Kind::Place => "place",
            Kind::Changed => "changed",
            Kind::Hidden => "hidden",
            Kind::Total => "total",
            Kind::Formula => "formula",
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Fault {
    pub kind: Kind,
    pub sheet: String,
    /// `C224`; empty when no one cell is meant.
    pub cell: String,
    /// What is wrong and what was expected, for a clerk.
    pub say: String,
}
impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match (self.sheet.as_str(), self.cell.as_str()) {
            ("", _) => write!(f, "{}", self.say),
            (s, "") => write!(f, "Sheet “{s}”: {}", self.say),
            (s, c) => write!(f, "Sheet “{s}”, cell {c}: {}", self.say),
        }
    }
}
pub(crate) fn name(row: u32, col: u32) -> String {
    format!("{}{row}", refs::letters(col))
}
/// No more than this many are worth reading.
const MOST: usize = 50;
/// What the reading back found.
#[derive(Clone, Debug, Default)]
pub struct Found {
    /// Empty: the file may be handed over.
    pub faults: Vec<Fault>,
    /// What the old workbook does not show clearly enough to compare. The person is told that it was not checked.
    pub unsure: Vec<String>,
}
pub(crate) use Found as Faults;
impl Faults {
    pub fn unsure(&mut self, say: String) {
        if !self.unsure.contains(&say) {
            self.unsure.push(say);
        }
    }
    pub fn add(&mut self, kind: Kind, sheet: &str, at: Option<(u32, u32)>, say: String) {
        if self.faults.len() < MOST {
            self.faults.push(Fault {
                kind,
                sheet: sheet.into(),
                cell: at.map_or(String::new(), |(r, c)| name(r, c)),
                say,
            });
        }
    }
}
/// A line in the finished file: one of those that stood there, or one of the new.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Who {
    Old(usize),
    New(usize),
}
/// Everything the checks share.
pub(crate) struct Both<'a> {
    pub region: &'a Region,
    pub new: &'a [Record],
    pub before: &'a Workbook,
    pub after: &'a Workbook,
    pub plan: Plan,
    pub shifts: HashMap<String, Shift>,
    /// By sheet of the finished file, those of this list only.
    pub faces: BTreeMap<String, Face>,
}
impl Both<'_> {
    pub fn record(&self, w: Who) -> &Record {
        match w {
            Who::Old(i) => &self.region.rows[i],
            Who::New(i) => &self.new[i],
        }
    }
    pub fn grid(&self, sheet: &str) -> &Grid {
        self.after.sheet(sheet).expect("faces are made from sheets")
    }
}

/// Compares `after`, as it was written, with `before` and the lines that were meant.
///
/// `new` holds the lines given to the writer, cells in the order of `region.fields`; `Null` means the cell was left to
/// the workbook. `region` is the list as it was read from `before`.
pub fn check(before: &[u8], after: &[u8], region: &Region, new: &[Record]) -> Found {
    let mut out = Faults::default();
    let read = |b: &[u8], out: &mut Faults, what: &str| match read::workbook(b) {
        Ok(w) => Some(w),
        Err(e) => {
            out.add(
                Kind::File,
                "",
                None,
                format!("The {what} workbook cannot be read back: {e}."),
            );
            None
        }
    };
    let (Some(before), Some(after)) = (read(before, &mut out, "old"), read(after, &mut out, "new"))
    else {
        return out;
    };
    let plan = Plan::of(region, &before);
    let mut shifts = HashMap::new();
    for old in &before.sheets {
        let Some(now) = after.sheet(&old.name) else {
            out.add(Kind::Changed, &old.name, None, "this sheet is gone.".into());
            continue;
        };
        let lines = plan.sheets.get(&old.name);
        match align::align(old, now, lines) {
            Ok(s) => {
                shifts.insert(old.name.clone(), s);
            }
            Err(f) => out.faults.push(*f),
        }
    }
    // Where the old lines went is not known, so nothing further can be said with confidence.
    if !out.faults.is_empty() {
        return out;
    }
    let mut b = Both {
        region,
        new,
        before: &before,
        after: &after,
        plan,
        shifts,
        faces: BTreeMap::new(),
    };
    align::formulas(&b, &mut out);
    lines::place(&mut b, &mut out);
    lines::patterns(&b, &mut out);
    totals::check(&b, &mut out);
    let mut seen = std::collections::HashSet::new();
    out.faults
        .retain(|f| seen.insert((f.sheet.clone(), f.cell.clone(), f.say.clone())));
    out
}
