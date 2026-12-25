//! Which rows a report has: the date that puts a row on a report date, and the filter nobody wrote down.
use crate::anchor::Anchor;
use crate::base::*;
use crate::cell::*;
use crate::kids;
use crate::lab::*;
use crate::learn::Facts;
use crate::reg::*;
use crate::scope::*;
use chrono::{Datelike, Duration, NaiveDate, Weekday};
use model::*;
use std::collections::{BTreeSet, HashMap};

pub const DEPTH: usize = 3;
pub const NODES: usize = 110;
pub const DEAR: f32 = 19.0;
pub fn wide(db: &Db, f: &mut Frame) {
    widen(db, f, DEPTH, NODES, DEAR);
}

/// A guess at what one line of the workbook is, worked out as far as the rows go.
#[derive(Clone)]
pub struct Shape<'a, 'd> {
    pub lab: Lab<'a, 'd>,
    pub rule: RowRule,
    pub daily: bool,
    pub found: usize,
    pub extra: usize,
    /// Rows the rule makes that the workbook lacks: line of `frame`, report date.
    pub missing: Vec<(Vec<Value>, NaiveDate)>,
    /// The same as rows of the table, where a line is one row on one date.
    pub missing_row: Vec<u32>,
    /// Records no row stands for, or whose row the rule leaves out.
    pub strange: Vec<usize>,
    /// The fields a grouped line is told by, in the order of `rule.group_by`.
    pub by: Vec<usize>,
    pub group: bool,
    pub sure: bool,
}

pub fn offs(days: &BTreeSet<NaiveDate>) -> Vec<Weekday> {
    let mut c = [0; 7];
    days.iter()
        .for_each(|d| c[d.weekday().num_days_from_monday() as usize] += 1);
    if days.len() < 14 {
        return vec![Weekday::Sun];
    }
    use Weekday::*;
    [Mon, Tue, Wed, Thu, Fri, Sat, Sun]
        .into_iter()
        .zip(c)
        .filter(|x| x.1 * 40 < days.len())
        .map(|x| x.0)
        .collect()
}
/// The report date a row with date `x` belongs to.
fn report_day(w: &Window, x: NaiveDate, off: &[Weekday]) -> Option<NaiveDate> {
    match w {
        Window::Same => Some(x),
        Window::Offset(k) => x.checked_sub_signed(Duration::days(*k as i64)),
        Window::SameMonth => x.with_day(1),
        Window::PreviousWorkingDays => (1..15)
            .map(|k| x + Duration::days(k))
            .find(|d| !off.contains(&d.weekday())),
        _ => None,
    }
}
/// How the dates of rows stand to the report dates, and the share of pairs that do.
fn windows(p: &[(NaiveDate, NaiveDate)], off: &[Weekday]) -> Vec<(Window, f64)> {
    let n = p.len() as f64;
    if p.is_empty() {
        return vec![];
    }
    let share = |f: &dyn Fn(NaiveDate, NaiveDate) -> bool| {
        p.iter().filter(|(d, x)| f(*d, *x)).count() as f64 / n
    };
    let mut c: Map<i64, usize> = Map::default();
    p.iter()
        .for_each(|(d, x)| *c.entry((*x - *d).num_days()).or_default() += 1);
    let (k, m) = c.into_iter().max_by_key(|x| x.1).unwrap();
    let mut out = vec![];
    if k == 0 {
        out.push((Window::Same, m as f64 / n));
    } else if k.abs() <= 31 {
        out.push((Window::Offset(k as i32), m as f64 / n));
    }
    if k <= 0 {
        out.push((
            Window::PreviousWorkingDays,
            share(&|d, x| report_day(&Window::PreviousWorkingDays, x, off) == Some(d)),
        ));
        if p.iter().all(|x| x.0.day() == 1) {
            out.push((Window::SameMonth, share(&|d, x| x.with_day(1) == Some(d))));
        }
    }
    out.retain(|x| x.1 > 0.6);
    out
}

fn pred_joins(frame: &Frame, preds: &[&Pred], exprs: &[&Expr]) -> Vec<Join> {
    let mut used = vec![];
    preds.iter().for_each(|p| pred_aliases(p, &mut used));
    exprs.iter().for_each(|e| aliases(e, &mut used));
    frame.joins_for(&used)
}
fn plain_date(db: &Db, frame: &Frame, node: usize, c: usize) -> Expr {
    let e = col(
        &frame.nodes[node].alias,
        db.name(frame.nodes[node].table, c),
    );
    if db.col(frame.nodes[node].table, c).time {
        call(Func::DateOnly, vec![e])
    } else {
        e
    }
}

/// One line is one row of a table (seen once, or again on every date it is open).
pub fn single<'a, 'd>(db: &'a Db<'d>, reg: &'a Reg<'a>, a: &Anchor) -> Option<Shape<'a, 'd>> {
    let lines: Vec<usize> = (0..reg.n()).filter(|r| a.ties[*r] == 1).collect();
    if lines.len() < 3 {
        return None;
    }
    let rows: Vec<u32> = lines.iter().map(|r| a.row[*r]).collect();
    let days: Vec<Option<NaiveDate>> = lines.iter().map(|r| reg.d[*r]).collect();
    let mut once: Map<u32, u32> = Map::default();
    rows.iter().for_each(|r| *once.entry(*r).or_default() += 1);
    let daily = (once.len() as f64) < rows.len() as f64 * 0.6;
    let mut frame = Frame::new("row", a.table, rows.clone(), days.clone());
    wide(db, &mut frame);
    let held: Vec<bool> = lines.iter().map(|r| reg.held[*r]).collect();
    let lab = Lab {
        db,
        reg,
        scope: Scope { frame, group: None },
        line: lines.clone(),
        held,
    };
    let mut s = Shape {
        lab,
        rule: RowRule {
            table: db.raw.tables[a.table].name.clone(),
            joins: vec![],
            filter: Pred::True,
            group_by: vec![],
            having: Pred::True,
            day: None,
            order_by: vec![],
        },
        daily,
        found: 0,
        extra: 0,
        missing: vec![],
        missing_row: vec![],
        strange: vec![],
        by: vec![],
        group: false,
        sure: false,
    };
    if daily {
        open_rows(&mut s, a);
        return Some(s);
    }
    // one date, or a few far apart: a list of what was open then looks like a list of everything
    let dates = reg.d.iter().flatten().collect::<BTreeSet<_>>().len();
    let whole = reg.d.iter().all(|d| d.is_some());
    let mut open = (whole && dates > 0 && dates * 5 <= reg.n()).then(|| s.clone());
    dated_rows(&mut s, a);
    let f1 = |s: &Shape| 2.0 * s.found as f64 / (s.found + s.extra + reg.n()) as f64;
    if let Some(o) = open.as_mut().filter(|_| f1(&s) < 0.97) {
        o.daily = true;
        open_rows(o, a);
        if f1(o) > f1(&s) + 0.03 {
            return open;
        }
    }
    Some(s)
}

/// Every row belongs to one report date.
fn dated_rows(s: &mut Shape, a: &Anchor) {
    let (db, reg) = (s.lab.db, s.lab.reg);
    let n = db.rows(a.table);
    let row_of: HashMap<u32, usize> = s.lab.line.iter().map(|r| (a.row[*r], *r)).collect();
    let fr = &s.lab.scope.frame;
    struct Try {
        day: usize,
        node: usize,
        col: usize,
        window: Window,
        rows: Vec<u32>,
        d: Vec<Option<NaiveDate>>,
        score: f64,
    }
    let mut tries: Vec<Try> = vec![];
    let day_fields = reg.days();
    for (rank, &df) in day_fields.iter().take(4).enumerate() {
        let d_of = |r: usize| reg.f[df].y[r].as_date();
        let covered: BTreeSet<NaiveDate> = (0..reg.n()).filter_map(d_of).collect();
        let off = offs(&covered);
        for (i, node) in fr
            .nodes
            .iter()
            .enumerate()
            .filter(|x| x.1.depth <= 1 && x.1.cost < 9.0)
        {
            for c in 0..db.width(node.table) {
                if !db.col(node.table, c).date {
                    continue;
                }
                let p: Vec<(NaiveDate, NaiveDate)> = (0..fr.n)
                    .filter_map(|l| Some((d_of(s.lab.line[l])?, fr.value(db, i, c, l).as_date()?)))
                    .collect();
                if p.len() * 2 < fr.n {
                    continue;
                }
                for (w, share) in windows(&p, &off) {
                    // the same lookup for all rows of the table
                    let mut all = Frame::new("row", a.table, (0..n as u32).collect(), vec![]);
                    let at = if i == 0 {
                        0
                    } else {
                        all.follow(db, 0, node.link.as_ref().unwrap())
                    };
                    let cells = db.col(node.table, c);
                    let (mut rows, mut d) = (vec![], vec![]);
                    for r in 0..n {
                        if all.rows[at][r] == NONE {
                            continue;
                        }
                        let Some(x) = cells.cell(all.rows[at][r] as usize).as_date() else {
                            continue;
                        };
                        if let Some(rd) = report_day(&w, x, &off) {
                            if covered.contains(&rd) {
                                rows.push(r as u32);
                                d.push(Some(rd));
                            }
                        }
                    }
                    let hit = rows.iter().filter(|r| row_of.contains_key(r)).count();
                    if hit == 0 {
                        continue;
                    }
                    let score = share * hit as f64 / fr.n as f64
                        - (rows.len() - hit) as f64 / rows.len() as f64 * 0.3
                        - rank as f64 * 0.01
                        - node.cost as f64 * 0.004
                        - c as f64 * 0.0005
                        + if w == Window::Same { 0.02 } else { 0.0 };
                    tries.push(Try {
                        day: df,
                        node: i,
                        col: c,
                        window: w,
                        rows,
                        d,
                        score,
                    });
                }
            }
        }
    }
    tries.sort_by(|a, b| b.score.total_cmp(&a.score));
    tries.dedup_by(|a, b| a.rows == b.rows && a.day == b.day);
    tries.truncate(4);
    if tries.is_empty() {
        // no date tells: a list of everything, or of everything with a mark
        if day_fields.is_empty() || reg.day.is_none() {
            let rows: Vec<u32> = (0..n as u32).collect();
            let d = vec![None; n];
            tries.push(Try {
                day: usize::MAX,
                node: 0,
                col: 0,
                window: Window::Same,
                rows,
                d,
                score: 0.0,
            });
        } else {
            s.strange = vec![];
            return;
        }
    }
    let mut best: Option<(f64, usize, Vec<Pred>, Vec<bool>, Frame)> = None;
    for (ti, t) in tries.iter().enumerate() {
        let mut held_days: Vec<NaiveDate> =
            t.d.iter()
                .flatten()
                .copied()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
        let cut = if held_days.len() >= 4 {
            held_days
                .split_off(held_days.len() - (held_days.len() / 4).max(1))
                .first()
                .copied()
        } else {
            None
        };
        let good: Vec<bool> = t.rows.iter().map(|r| row_of.contains_key(r)).collect();
        // enough strangers to learn from, not a million of them
        let strangers = good.iter().filter(|g| !**g).count();
        let step = (strangers / 24_000).max(1);
        let mut k = 0;
        let keep: Vec<usize> = (0..good.len())
            .filter(|i| {
                good[*i] || {
                    k += 1;
                    k % step == 0
                }
            })
            .collect();
        let mut frame = Frame::new(
            "row",
            a.table,
            keep.iter().map(|i| t.rows[*i]).collect(),
            keep.iter().map(|i| t.d[*i]).collect(),
        );
        wide(db, &mut frame);
        let good: Vec<bool> = keep.iter().map(|i| good[*i]).collect();
        let train: Vec<bool> = frame
            .day
            .iter()
            .map(|d| cut.is_none() || *d < cut)
            .collect();
        // the row's own columns first; a lookup must earn its place
        for (far, facts) in [
            Facts::new(db, &frame, 9.0, false).near(),
            Facts::new(db, &frame, 9.0, false),
        ]
        .into_iter()
        .enumerate()
        {
            let (preds, _) = facts.filter(&train, &good, 1);
            let mask = Scope {
                frame: frame.clone(),
                group: None,
            }
            .test(db, &and(preds.clone()));
            let (mut hit, mut extra) = (0usize, 0usize);
            for i in 0..mask.len() {
                if mask[i] {
                    if good[i] {
                        hit += 1
                    } else {
                        extra += step
                    }
                }
            }
            let f1 = 2.0 * hit as f64 / (hit + extra + s.lab.line.len()) as f64;
            let q = f1 - ti as f64 * 0.002 - preds.len() as f64 * 0.002 - far as f64 * 0.004;
            if best.as_ref().is_none_or(|b| q > b.0) {
                best = Some((q, ti, preds, mask, frame.clone()));
            }
        }
    }
    let Some((_, ti, preds, mask, frame)) = best else {
        return;
    };
    let t = &tries[ti];
    let dated = t.day != usize::MAX;
    if dated {
        s.rule.day = Some(DayRule {
            date: plain_date(db, fr, t.node, t.col),
            window: t.window.clone(),
        });
    }
    s.rule.filter = and(preds);
    s.rule.joins = pred_joins(
        &frame,
        &[&s.rule.filter],
        &s.rule.day.iter().map(|d| &d.date).collect::<Vec<_>>(),
    );
    s.rule.order_by = vec![];
    // the lines' report dates follow the field that was chosen
    if dated && Some(t.day) != reg.day {
        for (l, r) in s.lab.line.iter().enumerate() {
            s.lab.scope.frame.day[l] = reg.f[t.day].y[*r].as_date();
        }
    }
    let mut inside: Set<u32> = Set::default();
    for i in 0..mask.len() {
        if mask[i] {
            let r = frame.rows[0][i];
            if let Some(_rec) = row_of.get(&r) {
                inside.insert(r);
            } else if let Some(d) = frame.day[i].or(NaiveDate::from_ymd_opt(1900, 1, 1)) {
                s.extra += 1;
                s.missing.push((key_values(db, reg, a, r), d));
                s.missing_row.push(r);
            }
        }
    }
    s.found = inside.len();
    let assigned: Set<usize> = s.lab.line.iter().copied().collect();
    s.strange = (0..reg.n())
        .filter(|r| !assigned.contains(r) || !inside.contains(&a.row[*r]))
        .collect();
    s.sure = s.found * 100 >= reg.n() * 93 && s.extra * 100 <= s.found * 6;
}

/// What a row would show in the fields that pin it down, to name it for people.
fn key_values(db: &Db, reg: &Reg, a: &Anchor, r: u32) -> Vec<Value> {
    let mut v = vec![Value::Null; reg.f.len()];
    for t in &a.attrs {
        let row = a.frame.rows[t.node][r as usize];
        if row != NONE {
            v[t.f] = db
                .cell(a.frame.nodes[t.node].table, t.col, row as usize)
                .clone();
        }
    }
    v
}

/// The same row stands on many dates: a list of what exists or is open on the day.
fn open_rows(s: &mut Shape, a: &Anchor) {
    let (db, reg) = (s.lab.db, s.lab.reg);
    let mut days: Vec<NaiveDate> = reg
        .d
        .iter()
        .flatten()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if days.is_empty() {
        return;
    }
    let all = days.len();
    let step = all.div_ceil(16);
    days = days.into_iter().rev().step_by(step).collect();
    days.reverse();
    let n = db.rows(a.table);
    let mut there: std::collections::HashSet<(u32, NaiveDate)> = Default::default();
    for r in &s.lab.line {
        if let Some(d) = reg.d[*r] {
            there.insert((a.row[*r], d));
        }
    }
    let ever: Set<u32> = there.iter().map(|x| x.0).collect();
    let thin = (n * days.len() / 40_000).max(1);
    let (mut rows, mut d) = (vec![], vec![]);
    for r in 0..n as u32 {
        if ever.contains(&r) || r as usize % thin == 0 {
            for x in &days {
                rows.push(r);
                d.push(Some(*x));
            }
        }
    }
    let good: Vec<bool> = rows
        .iter()
        .zip(&d)
        .map(|(r, d)| there.contains(&(*r, d.unwrap())))
        .collect();
    let mut frame = Frame::new("row", a.table, rows, d);
    wide(db, &mut frame);
    let cut = if days.len() >= 4 {
        Some(days[days.len() - days.len() / 4])
    } else {
        None
    };
    let train: Vec<bool> = frame
        .day
        .iter()
        .map(|d| cut.is_none() || *d < cut)
        .collect();
    let facts = Facts::new(db, &frame, 9.0, true);
    let (preds, _) = facts.filter(&train, &good, 1);
    let filter = and(preds);
    let mask = Scope {
        frame: frame.clone(),
        group: None,
    }
    .test(db, &filter);
    let (mut hit, mut extra) = (0, 0);
    for i in 0..mask.len() {
        if mask[i] {
            if good[i] {
                hit += 1
            } else {
                extra += if ever.contains(&frame.rows[0][i]) {
                    1
                } else {
                    thin
                }
            }
        }
    }
    let want = good.iter().filter(|g| **g).count().max(1);
    let mut filter = filter;
    if extra * 100 > hit.max(1) * 2 && !db.time.late() {
        // the strangers that are left, all of them, with what is known one step further away
        if let Some((p, h, e)) = closer(db, a.table, &filter, &days, &there) {
            let (h, e) = (h * want as f64, e * want as f64);
            if h >= hit as f64 * 0.97 && e * 2.0 < extra as f64 {
                (filter, hit, extra) = (p, h.round() as usize, e.round() as usize);
            }
        }
    }
    if extra * 100 > hit.max(1) * 2 && !db.time.late() {
        // what is closed by rows of another table: all of it sent, paid, brought back by that day
        let at: Vec<usize> = (0..mask.len()).filter(|i| mask[*i]).collect();
        let few: Vec<usize> = at
            .iter()
            .copied()
            .step_by((at.len() / 2500).max(1))
            .collect();
        if let Some(p) = settled_by(db, a, &frame.pick(&few), &pick(&good, &few)) {
            let m = Scope {
                frame: frame.pick(&at),
                group: None,
            }
            .test(db, &p);
            let (mut h, mut e) = (0, 0);
            for (i, m) in at.iter().zip(&m) {
                if *m && good[*i] {
                    h += 1;
                } else if *m {
                    e += if ever.contains(&frame.rows[0][*i]) {
                        1
                    } else {
                        thin
                    };
                }
            }
            if h * 100 >= hit * 97 && e * 2 < extra {
                (filter, hit, extra) = (and(vec![filter, p]), h, e);
            }
        }
    }
    if ever.len() <= 80 && days.len() >= 4 && extra * 100 > hit.max(1) * 3 {
        // nothing in the data picks these few: people did, and always the same ones
        if let Some((p, h, e)) = by_name(&frame, db, &good, days.len()) {
            if h * 100 >= hit * 97 && e * 3 < extra {
                (filter, hit, extra) = (p, h, e);
            }
        }
    }
    // a report made on the first, or the last, of every month
    let every = |f: &dyn Fn(NaiveDate) -> bool| reg.d.iter().flatten().all(|d| f(*d));
    let day = |e: Expr| cmp_pred(call(Func::Day, vec![e]), Op::Eq, Expr::Const(Value::Int(1)));
    let next = |d: NaiveDate| d.succ_opt().is_some_and(|d| d.day() == 1);
    if every(&|d| d.day() == 1) {
        filter = and(vec![day(Expr::ReportDate), filter]);
    } else if every(&next) {
        let e = call(
            Func::AddDays,
            vec![Expr::ReportDate, Expr::Const(Value::Int(1))],
        );
        filter = and(vec![day(e), filter]);
    }
    // every date there is: the row does not hang on it unless the filter says so
    s.rule.day = Some(DayRule {
        date: Expr::Const(Value::Date(NaiveDate::from_ymd_opt(1900, 1, 1).unwrap())),
        window: Window::UpTo,
    });
    s.rule.joins = pred_joins(&frame, &[&filter], &[]);
    s.rule.filter = filter;
    let scale = reg.n() as f64 / want as f64;
    s.found = ((hit as f64 * scale) as usize).min(reg.n());
    s.extra = (extra as f64 * scale) as usize;
    s.sure = s.found * 100 >= reg.n() * 93 && s.extra * 100 <= s.found * 6;
}

/// More conditions for rows that pass the ones known, learnt on all of these and not on a sample. Which share
/// of the listed rows they keep, and how many others come with them, as a share of the listed.
fn closer(
    db: &Db,
    t: usize,
    filter: &Pred,
    days: &[NaiveDate],
    there: &std::collections::HashSet<(u32, NaiveDate)>,
) -> Option<(Pred, f64, f64)> {
    let n = db.rows(t);
    let most = (1_600_000 / n.max(1)).clamp(1, 8);
    let step = days.len().div_ceil(most);
    let days: Vec<NaiveDate> = days.iter().rev().step_by(step).copied().collect();
    let part = 60_000 / days.len();
    let kept: Vec<Vec<(u32, NaiveDate)>> = par(n.div_ceil(part), |k| {
        if db.time.late() {
            return vec![];
        }
        let (mut rows, mut d) = (vec![], vec![]);
        for r in k * part..((k + 1) * part).min(n) {
            for x in &days {
                rows.push(r as u32);
                d.push(Some(*x));
            }
        }
        let mut frame = Frame::new("row", t, rows, d);
        wide(db, &mut frame);
        let s = Scope { frame, group: None };
        let ok = s.test(db, filter);
        (0..ok.len())
            .filter(|i| ok[*i])
            .map(|i| (s.frame.rows[0][i], s.frame.day[i].unwrap()))
            .collect()
    });
    let mut kept: Vec<(u32, NaiveDate)> = kept.into_iter().flatten().collect();
    if db.time.late() || kept.is_empty() {
        return None;
    }
    let listed = there.iter().filter(|x| days.contains(&x.1)).count().max(1) as f64;
    let thin = kept.len().div_ceil(120_000);
    kept = kept.into_iter().step_by(thin).collect();
    let good: Vec<bool> = kept.iter().map(|x| there.contains(x)).collect();
    let (rows, d): (Vec<u32>, Vec<NaiveDate>) = kept.into_iter().unzip();
    let mut frame = Frame::new("row", t, rows, d.into_iter().map(Some).collect());
    wide(db, &mut frame);
    let facts = Facts::new(db, &frame, 16.0, true).with_heads(db, &frame, 16.0);
    let (more, mask) = facts.filter(&vec![true; frame.n], &good, 1);
    if more.is_empty() {
        return None;
    }
    let count = |want: bool| {
        (0..mask.len())
            .filter(|i| mask[*i] && good[*i] == want)
            .count()
    };
    let share = |k: usize| (k * thin) as f64 / listed;
    let mut all = vec![filter.clone()];
    all.extend(more);
    Some((and(all), share(count(true)), share(count(false))))
}
fn pick(v: &[bool], at: &[usize]) -> Vec<bool> {
    at.iter().map(|i| v[*i]).collect()
}
/// The condition that something is left of a quantity, or that nothing was booked yet, by rows of another
/// table up to the report date.
fn settled_by(db: &Db, a: &Anchor, frame: &Frame, good: &[bool]) -> Option<Pred> {
    let mut lone = Frame::new("row", a.table, frame.rows[0].clone(), frame.day.clone());
    wide(db, &mut lone);
    let scope = Scope {
        frame: lone,
        group: None,
    };
    let sets = crate::kids::sets(db, &scope, true, &[], &[]);
    let n = scope.frame.n;
    let own: Vec<(Expr, Vec<f64>)> = (0..db.width(a.table))
        .filter(|c| {
            let k = db.col(a.table, *c);
            k.numeric && !k.code && k.min != k.max
        })
        .map(|c| {
            let v = (0..n)
                .map(|j| number(&scope.frame.value(db, 0, c, j)).unwrap_or(0.0))
                .collect();
            (col("row", db.name(a.table, c)), v)
        })
        .collect();
    let all = good.iter().filter(|g| **g).count() as f64;
    let bad = n as f64 - all;
    let mut best: Option<(f64, Pred)> = None;
    let zero = || Expr::Const(Value::Int(0));
    for k in &sets {
        for (e, cost, t) in crate::kids::totals(db, k, n) {
            let sum = e;
            let mut offer = |p: Pred, m: &dyn Fn(f64, usize) -> bool, more: f64| {
                let (mut h, mut x) = (0.0, 0.0);
                for i in 0..n {
                    let t = if t[i].is_nan() { 0.0 } else { t[i] };
                    if m(t, i) {
                        h += good[i] as u8 as f64;
                        x += !good[i] as u8 as f64;
                    }
                }
                if h < all * 0.97 {
                    return;
                }
                let s = (bad - x) - (all - h) * 3.0 - bad * 0.002 * (cost as f64 + more);
                if s > bad * 0.4 && best.as_ref().is_none_or(|b| s > b.0) {
                    best = Some((s, p));
                }
            };
            offer(cmp_pred(sum.clone(), Op::Eq, zero()), &|t, _| t == 0.0, 0.0);
            for (o, v) in &own {
                let left = call(Func::Sub, vec![o.clone(), sum.clone()]);
                offer(cmp_pred(left, Op::Gt, zero()), &|t, i| v[i] - t > 1e-6, 1.0);
            }
        }
    }
    best.map(|b| b.1)
}

/// The rows named one by one, by a column that tells them apart.
fn by_name(frame: &Frame, db: &Db, good: &[bool], days: usize) -> Option<(Pred, usize, usize)> {
    let t = frame.nodes[0].table;
    let mut best: Option<(usize, usize)> = None;
    for c in 0..db.width(t) {
        let k = db.col(t, c);
        if k.date || k.blanks > 0 || k.numeric && !k.whole || db.distinct(t, c) < db.rows(t) {
            continue;
        }
        let word = matches!(db.cell(t, c, 0), Value::Text(_));
        if best.is_none_or(|b| (word as usize) > b.1) {
            best = Some((c, word as usize));
        }
    }
    let c = best?.0;
    let mut n: std::collections::BTreeMap<u32, usize> = Default::default();
    (0..frame.n)
        .filter(|i| good[*i])
        .for_each(|i| *n.entry(frame.rows[0][i]).or_default() += 1);
    let few: Vec<u32> = n
        .iter()
        .filter(|x| *x.1 * 2 >= days)
        .map(|x| *x.0)
        .collect();
    if few.is_empty() {
        return None;
    }
    let (mut hit, mut extra) = (0, 0);
    for i in (0..frame.n).filter(|i| few.contains(&frame.rows[0][*i])) {
        if good[i] {
            hit += 1
        } else {
            extra += 1
        }
    }
    let values = few
        .iter()
        .map(|r| db.cell(t, c, *r as usize).clone())
        .collect();
    let of = Box::new(col("row", db.name(t, c)));
    Some((Pred::In { of, values }, hit, extra))
}

/// One line is many rows taken together: per day, per day and worker, per month and buyer.
pub struct Plan {
    pub table: usize,
    pub node: usize,
    pub col: usize,
    pub window: Window,
    /// Field of the region and the column that holds it.
    pub by: Vec<(usize, usize, usize)>,
    pub quality: f64,
}

/// Fields that tell the records apart besides the date; None when they do not.
pub fn record_key(reg: &Reg, among: &[usize]) -> Option<Vec<usize>> {
    let day: Vec<Key> = reg.d.iter().map(|d| d.map_or(BLANK, date_key)).collect();
    let n = reg.n();
    let count = |by: &[usize]| {
        let mut s: Set<Key> = Set::default();
        (0..n).for_each(|r| {
            s.insert(by.iter().fold(day[r], |h, f| mix(h, reg.f[*f].keys[r])));
        });
        s.len()
    };
    let mut by: Vec<usize> = vec![];
    let mut have = count(&by);
    while have * 100 < n * 96 {
        let (c, f) = among
            .iter()
            .filter(|f| !by.contains(f))
            .map(|f| {
                let mut b = by.clone();
                b.push(*f);
                (count(&b), std::cmp::Reverse(*f))
            })
            .max()?;
        if c <= have {
            return None;
        }
        have = c;
        by.push(f.0);
    }
    Some(by)
}

/// `whole`: every line is all rows of its date, whatever else is in it.
pub fn plans(db: &Db, reg: &Reg, anchors: &[Anchor], whole: bool) -> Vec<Plan> {
    let Some(df) = reg.day else { return vec![] };
    let covered: BTreeSet<NaiveDate> = reg.d.iter().flatten().copied().collect();
    if covered.len() < 3 {
        return vec![];
    }
    let off = offs(&covered);
    let monthly = covered.iter().all(|d| d.day() == 1);
    let mut out = vec![];
    let mut try_table = |frame: &Frame, by: Vec<(usize, usize, usize)>, table: usize| {
        for (i, node) in frame
            .nodes
            .iter()
            .enumerate()
            .filter(|x| x.1.depth <= 1 && x.1.cost < 9.0)
        {
            for c in 0..db.width(node.table) {
                if !db.col(node.table, c).date {
                    continue;
                }
                let ws: &[Window] = if monthly {
                    &[Window::SameMonth]
                } else {
                    &[Window::Same, Window::PreviousWorkingDays]
                };
                for w in ws {
                    // share of the workbook's dates on which this table has rows
                    let cells = db.col(node.table, c);
                    let have: BTreeSet<NaiveDate> = cells
                        .values()
                        .filter_map(|v| report_day(w, v.as_date()?, &off))
                        .collect();
                    let share = covered.iter().filter(|d| have.contains(d)).count() as f64
                        / covered.len() as f64;
                    if share >= 0.8 {
                        let q = share
                            - node.cost as f64 * 0.02
                            - c as f64 * 0.001
                            - if *w == Window::PreviousWorkingDays {
                                0.05
                            } else {
                                0.0
                            };
                        out.push(Plan {
                            table,
                            node: i,
                            col: c,
                            window: w.clone(),
                            by: by.clone(),
                            quality: q,
                        });
                    }
                }
            }
        }
    };
    if whole || record_key(reg, &[]).is_some() {
        for t in 0..db.n() {
            if db.rows(t) < 3 {
                continue;
            }
            let mut frame = Frame::new("row", t, vec![0], vec![None]);
            wide(db, &mut frame);
            try_table(&frame, vec![], t);
        }
    } else {
        for a in anchors {
            let among: Vec<usize> = a
                .attrs
                .iter()
                .filter(|x| {
                    x.f != df
                        && x.rate > 0.75
                        && (reg.f[x.f].is != Is::Number || reg.f[x.f].dec == 0)
                })
                .map(|x| x.f)
                .collect();
            let Some(by) = record_key(reg, &among) else {
                continue;
            };
            // the same lookups under the names of the wide frame
            let mut frame = Frame::new("row", a.table, vec![0], vec![None]);
            wide(db, &mut frame);
            let mut names: Vec<(usize, usize, usize)> = vec![];
            for f in by {
                let x = a.attrs.iter().find(|x| x.f == f).unwrap();
                let old = &a.frame.nodes[x.node];
                let Some(i) = frame
                    .nodes
                    .iter()
                    .position(|n| n.table == old.table && path(&frame, n) == path(&a.frame, old))
                else {
                    continue;
                };
                names.push((f, i, x.col));
            }
            try_table(&frame, names, a.table);
        }
    }
    out.sort_by(|a, b| b.quality.total_cmp(&a.quality));
    out
}
fn path(f: &Frame, n: &Node) -> Vec<(usize, String)> {
    let mut out = vec![];
    let mut n = n;
    while let Some(l) = &n.link {
        out.push((l.to, format!("{:?}", l.on)));
        n = &f.nodes[n.parent];
    }
    out
}

/// The rows a plan covers, each with the key of its group; the frame they are looked up from, and the date's place in it.
fn members(db: &Db, reg: &Reg, p: &Plan, filter: &Pred) -> (Frame, Vec<Key>, Frame) {
    let covered: BTreeSet<NaiveDate> = reg.d.iter().flatten().copied().collect();
    let off = offs(&covered);
    let n = db.rows(p.table);
    // lookups once per row of the table that has a covered date
    let mut frame = Frame::new("row", p.table, (0..n as u32).collect(), vec![None; n]);
    let mut probe = Frame::new("row", p.table, vec![0], vec![None]);
    wide(db, &mut probe);
    let at = follow_like(db, &mut frame, &probe, p.node);
    let cells = db.col(frame.nodes[at].table, p.col);
    let mut rows = vec![];
    let mut days = vec![];
    for r in 0..n {
        if frame.rows[at][r] != NONE {
            if let Some(d) = cells
                .cell(frame.rows[at][r] as usize)
                .as_date()
                .and_then(|x| report_day(&p.window, x, &off))
                .filter(|d| covered.contains(d))
            {
                rows.push(r as u32);
                days.push(Some(d));
            }
        }
    }
    let mut frame = Frame::new("row", p.table, rows, days);
    wide(db, &mut frame);
    if *filter != Pred::True {
        let ok = Scope {
            frame: frame.clone(),
            group: None,
        }
        .test(db, filter);
        frame = frame.pick(&(0..frame.n).filter(|i| ok[*i]).collect::<Vec<_>>());
    }
    let part: Vec<Vec<Key>> =
        p.by.iter()
            .map(|(_, node, c)| {
                frame.keys(
                    db,
                    &col(
                        &frame.nodes[*node].alias,
                        db.name(frame.nodes[*node].table, *c),
                    ),
                )
            })
            .collect();
    let k: Vec<Key> = (0..frame.n)
        .map(|i| {
            if part.iter().any(|p| p[i] == BLANK) {
                BLANK
            } else {
                part.iter()
                    .fold(date_key(frame.day[i].unwrap()), |h, p| mix(h, p[i]))
            }
        })
        .collect();
    (frame, k, probe)
}

/// Which rows stand behind the groups people list, when the plan makes many groups they do not.
/// `some`: conditions that some of the figures share.
pub fn sieve(db: &Db, reg: &Reg, p: &Plan, filter: &Pred, some: &[Pred]) -> Option<Pred> {
    let (frame, k, _) = members(db, reg, p, filter);
    let used: Set<Key> = (0..reg.n())
        .filter_map(|r| {
            let d = date_key(reg.d[r]?);
            Some(p.by.iter().fold(d, |h, (f, ..)| mix(h, reg.f[*f].keys[r])))
        })
        .collect();
    // enough of both kinds
    let step = (frame.n / 30_000).max(1);
    let keep: Vec<usize> = (0..frame.n)
        .filter(|i| k[*i] != BLANK && i % step == 0)
        .collect();
    let good: Vec<bool> = keep.iter().map(|i| used.contains(&k[*i])).collect();
    let keys: Vec<Key> = keep.iter().map(|i| k[*i]).collect();
    let frame = frame.pick(&keep);
    let groups = |on: &dyn Fn(usize) -> bool| count_groups(&keys, &good, on);
    let (all, strangers) = groups(&|_| true);
    if strangers == 0 || all == 0 {
        return None;
    }
    let scope = Scope { frame, group: None };
    let join = |q: Vec<Pred>| {
        let mut v = vec![filter.clone()];
        v.extend(q);
        and(v)
    };
    // enough of both kinds to learn from
    let mut kept: Vec<Pred> = vec![];
    let mut on = vec![true; keys.len()];
    if strangers * 100 > all * 6 {
        if let Some((_, q)) = best(db, &scope, &keys, &good, (all, strangers)) {
            on = scope.test(db, &q);
            kept.push(q);
        }
    }
    // what some figures leave out may be left out of the lines too
    let (_, mut extra) = groups(&|i| on[i]);
    for q in some {
        let t = scope.test(db, q);
        let (hit, e) = groups(&|i| on[i] && t[i]);
        if e * 10 < extra * 9 && hit * 1000 >= all * 990 {
            on.iter_mut().zip(&t).for_each(|(a, b)| *a &= b);
            kept.push(q.clone());
            extra = e;
        }
    }
    (!kept.is_empty()).then(|| join(kept))
}
/// The filter that keeps the rows of listed groups and leaves out the others.
fn best(
    db: &Db,
    scope: &Scope,
    keys: &[Key],
    good: &[bool],
    (all, strangers): (usize, usize),
) -> Option<(f64, Pred)> {
    let frame = &scope.frame;
    let mut days: Vec<NaiveDate> = frame.day.iter().flatten().copied().collect();
    days.sort_unstable();
    days.dedup();
    let cut = (days.len() >= 4).then(|| days[days.len() - days.len() / 4]);
    let train: Vec<bool> = frame
        .day
        .iter()
        .map(|d| cut.is_none() || *d < cut)
        .collect();
    let mut best: Option<(f64, Pred)> = None;
    for facts in [
        Facts::new(db, frame, 9.0, false).near(),
        Facts::new(db, frame, 9.0, false),
    ] {
        let (preds, _) = facts.filter(&train, good, 1);
        let n = preds.len();
        if n == 0 {
            continue;
        }
        let pred = and(preds);
        let on = scope.test(db, &pred);
        let (hit, extra) = count_groups(keys, good, &|i| on[i]);
        let f1 = 2.0 * hit as f64 / (hit + extra + all) as f64 - n as f64 * 0.002;
        // it must take the strangers away and keep the others
        if hit * 100 >= all * 95
            && extra * 3 < strangers
            && best.as_ref().is_none_or(|b| f1 > b.0 + 0.004)
        {
            best = Some((f1, pred));
        }
    }
    best
}
/// Groups people list and groups they do not, among the rows that are `on`.
fn count_groups(keys: &[Key], good: &[bool], on: &dyn Fn(usize) -> bool) -> (usize, usize) {
    let (mut a, mut b): (Set<Key>, Set<Key>) = Default::default();
    for i in (0..keys.len()).filter(|i| on(*i)) {
        if good[i] {
            a.insert(keys[i]);
        } else {
            b.insert(keys[i]);
        }
    }
    (a.len(), b.len())
}

/// The rows behind every record under a plan.
pub fn grouped<'a, 'd>(
    db: &'a Db<'d>,
    reg: &'a Reg<'a>,
    p: &Plan,
    filter: &Pred,
    most: usize,
) -> Option<Shape<'a, 'd>> {
    let (frame, k, probe) = members(db, reg, p, filter);
    let ix = Index::new(&k);
    let mut line = vec![];
    let mut start = vec![0u32];
    let mut at = vec![];
    let mut used: Set<Key> = Set::default();
    let step = reg.n().div_ceil(most).max(1);
    let mut strange = vec![];
    for r in 0..reg.n() {
        let Some(d) = reg.d[r] else { continue };
        let key =
            p.by.iter()
                .fold(date_key(d), |h, (f, ..)| mix(h, reg.f[*f].keys[r]));
        let rows = ix.get(key);
        if rows.is_empty() {
            strange.push(r);
            continue;
        }
        used.insert(key);
        if r % step == 0 {
            line.push(r);
            at.extend(rows.iter().map(|x| *x as usize));
            start.push(at.len() as u32);
        }
    }
    if line.len() < 3 || strange.len() * 2 > reg.n() {
        return None;
    }
    let kids = Kids {
        rest: Pred::True,
        frame: frame.pick(&at),
        start: start.clone(),
        out: vec![],
    };
    let first: Vec<usize> = (0..line.len()).map(|i| start[i] as usize).collect();
    let mut top = kids.frame.pick(&first);
    top.day = line.iter().map(|r| reg.d[*r]).collect();
    let held = line.iter().map(|r| reg.held[*r]).collect();
    let mut missing = vec![];
    let mut extra = 0;
    for (key, r) in ix.groups() {
        if !used.contains(&key) {
            extra += 1;
            let mut v = vec![Value::Null; reg.f.len()];
            for (f, node, c) in &p.by {
                v[*f] = frame.value(db, *node, *c, r[0] as usize).clone();
            }
            missing.push((v, frame.day[r[0] as usize].unwrap()));
        }
    }
    let group_by: Vec<Expr> =
        p.by.iter()
            .map(|(_, node, c)| {
                col(
                    &frame.nodes[*node].alias,
                    db.name(frame.nodes[*node].table, *c),
                )
            })
            .collect();
    let date = plain_date(
        db,
        &frame,
        follow_like(db, &mut frame.clone(), &probe, p.node),
        p.col,
    );
    let mut rule = RowRule {
        table: db.raw.tables[p.table].name.clone(),
        joins: vec![],
        filter: filter.clone(),
        group_by,
        having: Pred::True,
        day: Some(DayRule {
            date: date.clone(),
            window: p.window.clone(),
        }),
        order_by: vec![],
    };
    if rule.group_by.is_empty() {
        // one line per date
        rule.group_by.push(if p.window == Window::Same {
            date.clone()
        } else {
            Expr::ReportDate
        });
    }
    let mut e: Vec<&Expr> = rule.group_by.iter().collect();
    e.push(&date);
    rule.joins = pred_joins(&frame, &[filter], &e);
    let found = reg.n() - strange.len();
    Some(Shape {
        lab: Lab {
            db,
            reg,
            scope: Scope {
                frame: top,
                group: Some(kids),
            },
            line,
            held,
        },
        rule,
        daily: true,
        found,
        extra,
        missing,
        missing_row: vec![],
        sure: found * 100 >= reg.n() * 93 && extra * 100 <= found * 6,
        strange,
        by: p.by.iter().map(|x| x.0).collect(),
        group: true,
    })
}
/// Adds to `f` the chain of lookups that leads to `node` of `like`; returns where it stands.
fn follow_like(db: &Db, f: &mut Frame, like: &Frame, node: usize) -> usize {
    let mut chain = vec![];
    let mut i = node;
    while let Some(l) = &like.nodes[i].link {
        chain.push(l.clone());
        i = like.nodes[i].parent;
    }
    let mut at = 0;
    for l in chain.iter().rev() {
        at = f.follow(db, at, l);
    }
    at
}

/// Rows of the group that the records do not count: the filter all measures share, from the first measure that fits.
pub fn group_filter(
    db: &Db,
    reg: &Reg,
    p: &Plan,
    goals: &[usize],
) -> Option<(Pred, f64, Vec<Pred>)> {
    let s = grouped(db, reg, p, &Pred::True, 70)?;
    let set = kids::group_set(db, &s.lab.scope)?;
    let g: Vec<Goal> = goals.iter().map(|f| s.lab.goal(*f)).collect();
    let ident: Vec<usize> = (0..s.lab.line.len()).collect();
    let on: Vec<(&Goal, Vec<usize>)> = g.iter().map(|g| (g, ident.clone())).collect();
    let c = kids::numbers(&s.lab, std::slice::from_ref(&set), &ident, &on, false);
    let mut best: Vec<Option<(f64, Expr, f32)>> = vec![None; goals.len()];
    for (gi, e, cost, hits) in c {
        let q = hits - cost as f64 * 0.002;
        if best[gi].as_ref().is_none_or(|b| q > b.0) {
            best[gi] = Some((q, e, cost));
        }
    }
    let good: Vec<(f64, Vec<Pred>, usize)> = best
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            let b = b.as_ref()?;
            (b.0 > 0.7).then(|| (b.0, literals(&b.1), goals[i]))
        })
        .collect();
    if good.is_empty() {
        return None;
    }
    let value: f64 = good
        .iter()
        .map(|g| g.0 * (reg.f[g.2].distinct as f64).log2().max(0.5))
        .sum();
    // conditions that every measure shares belong to the rows
    let mut shared = good[0].1.clone();
    let mut some: Vec<Pred> = vec![];
    for g in &good {
        shared.retain(|p| g.1.contains(p));
        for p in &g.1 {
            if !some.contains(p) {
                some.push(p.clone());
            }
        }
    }
    some.retain(|p| !shared.contains(p));
    Some((and(shared), value, some))
}
pub fn literals(e: &Expr) -> Vec<Pred> {
    match e {
        Expr::Agg { filter, .. } => match filter {
            Pred::All(v) => v.clone(),
            Pred::True => vec![],
            p => vec![p.clone()],
        },
        Expr::Call { args, .. } => args.first().map(literals).unwrap_or_default(),
        _ => vec![],
    }
}
