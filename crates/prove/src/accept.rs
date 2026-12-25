//! The last word on every accepted column. Below `ENOUGH` literal agreement on the lines kept aside a column is
//! accepted only for one of the reasons listed here, each of which is tested.
use crate::def::Verdict;
use crate::prove::{ColumnResult, Say, Tally};

/// Right on this share of the lines kept aside, letter by letter.
pub const ENOUGH: f64 = 0.9;

/// Why a column may be accepted with less. There are no others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// One miss among 8 or 9 lines: below nine in ten, but no more than one slip of the hand.
    OneSlip,
    /// Few lines: every miss is a slip of the hand by itself, and not more of them than a book with a slip in
    /// twenty lines shows by chance.
    ExplainedSlips,
    /// "first": people change the value on some lines, and the app lets them.
    PeopleChangeIt,
    /// Typed, or a formula of the workbook: nothing of the database is claimed.
    NothingClaimed,
    /// A fixed value or a running number, where no line was kept aside to test it.
    NoneKept,
}
/// Slips in twenty lines that an old workbook may have.
const SLIPS: f64 = 0.05;
/// Would a book with one slip in twenty lines have `k` or more among `n` at least once in ten times? Exact.
pub fn by_chance(k: usize, n: usize) -> bool {
    let (mut term, mut below) = ((1.0 - SLIPS).powi(n as i32), 0.0);
    for i in 0..k.min(n + 1) {
        below += term;
        term *= (n - i) as f64 / (i + 1) as f64 * SLIPS / (1.0 - SLIPS);
    }
    1.0 - below >= 0.1
}
pub fn reason(v: &Verdict, kept: Tally, explained: usize) -> Option<Reason> {
    match v {
        Verdict::Typed | Verdict::Formula => Some(Reason::NothingClaimed),
        Verdict::First if kept.rate() >= 0.75 => Some(Reason::PeopleChangeIt),
        Verdict::Constant(_) | Verdict::Blank | Verdict::Running(_) if kept.all == 0 => {
            Some(Reason::NoneKept)
        }
        _ if kept.all >= 8 && kept.all - kept.right == 1 => Some(Reason::OneSlip),
        Verdict::Sql
            if explained == kept.all - kept.right
                && kept.all > 0
                && by_chance(explained, kept.all) =>
        {
            Some(Reason::ExplainedSlips)
        }
        _ => None,
    }
}
/// Takes the acceptance back where the lines kept aside do not carry it.
pub fn guard(c: &mut ColumnResult) {
    let Some(v) = &c.verdict else { return };
    if c.say == Say::Accepted && c.kept.rate() < ENOUGH && reason(v, c.kept, c.explained).is_none()
    {
        c.say = Say::NotSure;
        c.why = "not right often enough on the lines kept aside".into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn slips(v: Verdict, right: usize, all: usize, explained: usize) -> Say {
        let mut c = ColumnResult {
            heading: "A".into(),
            verdict: Some(v),
            open: Tally { right: 99, all: 99 },
            kept: Tally { right, all },
            beyond: 1.0,
            say: Say::Accepted,
            why: String::new(),
            words: None,
            doubt: None,
            explained,
        };
        guard(&mut c);
        c.say
    }
    fn say(v: Verdict, right: usize, all: usize) -> Say {
        slips(v, right, all, 0)
    }
    #[test]
    fn as_many_slips_as_a_book_has() {
        // 3 of 26 and 5 of 51 happen, 4 of 26 and 7 of 51 hardly
        assert!(by_chance(3, 26) && !by_chance(4, 26));
        assert!(by_chance(5, 51) && !by_chance(7, 51));
        assert!(by_chance(0, 5) && !by_chance(2, 5));
        assert!(!by_chance(5, 5));
        assert_eq!(slips(Verdict::Sql, 23, 26, 3), Say::Accepted);
        // one of them is no slip, or there are too many
        assert_eq!(slips(Verdict::Sql, 23, 26, 2), Say::NotSure);
        assert_eq!(slips(Verdict::Sql, 22, 26, 4), Say::NotSure);
    }
    #[test]
    fn below_nine_in_ten_only_with_a_reason() {
        use Say::*;
        assert_eq!(say(Verdict::Sql, 90, 100), Accepted);
        assert_eq!(say(Verdict::Sql, 89, 100), NotSure);
        assert_eq!(say(Verdict::Sql, 0, 40), NotSure);
        assert_eq!(say(Verdict::Sql, 0, 0), NotSure);
        // one slip
        assert_eq!(say(Verdict::Sql, 7, 8), Accepted);
        assert_eq!(say(Verdict::Sql, 6, 7), NotSure);
        assert_eq!(say(Verdict::Sql, 6, 8), NotSure);
        // people change it
        assert_eq!(say(Verdict::First, 80, 100), Accepted);
        assert_eq!(say(Verdict::First, 70, 100), NotSure);
        // nothing claimed
        assert_eq!(say(Verdict::Typed, 0, 0), Accepted);
        assert_eq!(say(Verdict::Formula, 0, 0), Accepted);
        // none kept
        assert_eq!(say(Verdict::Blank, 0, 0), Accepted);
        assert_eq!(say(Verdict::Blank, 5, 10), NotSure);
        assert_eq!(say(Verdict::Running(None), 0, 0), Accepted);
    }
}
