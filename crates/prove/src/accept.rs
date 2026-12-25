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
    /// "first": people change the value on some lines, and the app lets them.
    PeopleChangeIt,
    /// Typed, or a formula of the workbook: nothing of the database is claimed.
    NothingClaimed,
    /// A fixed value or a running number, where no line was kept aside to test it.
    NoneKept,
}
pub fn reason(v: &Verdict, kept: Tally) -> Option<Reason> {
    match v {
        Verdict::Typed | Verdict::Formula => Some(Reason::NothingClaimed),
        Verdict::First if kept.rate() >= 0.75 => Some(Reason::PeopleChangeIt),
        Verdict::Constant(_) | Verdict::Blank | Verdict::Running(_) if kept.all == 0 => {
            Some(Reason::NoneKept)
        }
        _ if kept.all >= 8 && kept.all - kept.right == 1 => Some(Reason::OneSlip),
        _ => None,
    }
}
/// Takes the acceptance back where the lines kept aside do not carry it.
pub fn guard(c: &mut ColumnResult) {
    let Some(v) = &c.verdict else { return };
    if c.say == Say::Accepted && c.kept.rate() < ENOUGH && reason(v, c.kept).is_none() {
        c.say = Say::NotSure;
        c.why = "not right often enough on the lines kept aside".into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn say(v: Verdict, right: usize, all: usize) -> Say {
        let mut c = ColumnResult {
            heading: "A".into(),
            verdict: Some(v),
            open: Tally { right: 99, all: 99 },
            kept: Tally { right, all },
            beyond: 1.0,
            say: Say::Accepted,
            why: String::new(),
            words: None,
        };
        guard(&mut c);
        c.say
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
