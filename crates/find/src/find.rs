//! One region from start to finish: what a line is, where every column comes from, what is wrong in the book.
use crate::anchor::{self, anchor, candidates, Anchor, Hits};
use crate::base::*;
use crate::cell::*;
use crate::explain;
use crate::kids;
use crate::lab::*;
use crate::mistakes;
use crate::names;
use crate::reg::*;
use crate::rows::{self, Shape};
use crate::scope::*;
use crate::solve::*;
use model::*;

macro_rules! say {
    ($o:expr, $($x:tt)*) => { if $o.verbose { eprintln!($($x)*) } };
}

#[derive(Clone, Debug, Default)]
pub struct Opts {
    /// Print what is tried (to tune the finder, never in the product).
    pub verbose: bool,
    /// How long the whole search may take; ten minutes when nothing is said. What is found by then is returned.
    pub minutes: Option<f64>,
}
/// Told when a report begins, and what came of it when it ends.
pub type Progress<'p> = &'p (dyn Fn(&str, f32) + Sync);

pub fn find(db: &Database, regions: &[Region], opts: &Opts, progress: Progress) -> Vec<Finding> {
    find_in(&Store::of(db), regions, opts, progress)
}
/// The same for tables that were packed one by one: a large copy never has to be in memory as a whole.
pub fn find_in(db: &Store, regions: &[Region], opts: &Opts, progress: Progress) -> Vec<Finding> {
    say!(opts, "tables packed in {} MB", db.bytes() >> 20);
    let db = Db::new(db);
    let end = (opts.minutes.unwrap_or(10.0).max(0.01) * 60_000.0) as u64;
    let mut out: Vec<Option<Finding>> = vec![None; regions.len()];
    let mut jobs: Vec<Job> = jobs(regions);
    // short reports first: what they do not need goes to the long ones
    jobs.sort_by(|a, b| a.work.total_cmp(&b.work));
    let (mut done, all) = (0, jobs.len().max(1));
    // reports that ran out of time get what is left in the end
    for round in 0..2 {
        if jobs.is_empty() {
            break;
        }
        let mut again = vec![];
        let mut work: f64 = jobs.iter().map(|j| j.work).sum();
        for (k, mut job) in jobs.into_iter().enumerate() {
            let left = end.saturating_sub(db.time.ms());
            let share = (left as f64 * (job.work / work).min(1.0)) as u64;
            work -= job.work;
            if round == 1 && share < job.had * 3 / 2 {
                continue;
            }
            let part = |k: usize| (k as f32 / all as f32).min(1.0);
            let r = job.all.as_ref().unwrap_or(&regions[job.of[0]]);
            progress(&r.id, part(if round == 0 { k } else { done }));
            let from = db.time.ms();
            let (f, late) = db.time.within(share, || {
                let f = region(&db, r, opts);
                (f, db.time.late())
            });
            db.tidy();
            done += (round == 0) as usize;
            let took = db.time.ms() - from;
            progress(&told(&f, took, late), part(done));
            if job.all.is_some() && !clear(&f) {
                // the lists are not one after all: each for itself
                let lists: Vec<Job> = job.of.iter().map(|i| Job::one(regions, *i)).collect();
                for (i, f) in job.of.iter().zip(apart(regions, &job.of, &f)) {
                    out[*i] = Some(f);
                }
                again.extend(lists);
                continue;
            }
            if round == 1 {
                let old: usize = job
                    .of
                    .iter()
                    .map(|i| out[*i].as_ref().map_or(0, rules_in))
                    .sum();
                if rules_in(&f) * job.of.len() < old {
                    continue;
                }
            }
            for (i, f) in job.of.iter().zip(apart(regions, &job.of, &f)) {
                out[*i] = Some(f);
            }
            if late {
                job.had = share;
                again.push(job);
            }
        }
        jobs = again;
    }
    out.into_iter()
        .zip(regions)
        .map(|(f, r)| {
            f.unwrap_or_else(|| Finding {
                region: r.id.clone(),
                ..Default::default()
            })
        })
        .collect()
}
/// One list to explain, or several with the same headings taken as one.
struct Job {
    of: Vec<usize>,
    all: Option<Region>,
    work: f64,
    /// The time it had and used up.
    had: u64,
}
impl Job {
    fn one(regions: &[Region], i: usize) -> Job {
        Job {
            of: vec![i],
            all: None,
            work: effort(&regions[i]),
            had: 0,
        }
    }
}
fn effort(r: &Region) -> f64 {
    let own = r
        .fields
        .iter()
        .filter(|f| !f.derived && f.formula.as_ref().is_none_or(|x| x.1 < 0.5))
        .count();
    (own + 2) as f64 * (r.rows.len().min(1200) as f64 + 60.0).sqrt()
}
/// Blocks of one workbook with the same headings are one long list: thirty days next to each other need one
/// search, not thirty, and a rule shows better on all of them.
fn jobs(regions: &[Region]) -> Vec<Job> {
    let head = |r: &Region| -> Vec<(String, bool)> {
        r.fields
            .iter()
            .map(|f| (f.heading.trim().to_uppercase(), f.derived))
            .collect()
    };
    let mut by: Vec<(Vec<usize>, Vec<(String, bool)>)> = vec![];
    for (i, r) in regions.iter().enumerate() {
        let h = head(r);
        let same = by.iter_mut().find(|(of, k)| {
            let o = &regions[of[0]];
            *k == h && o.workbook == r.workbook && o.layout == r.layout
        });
        match same {
            Some(b) => b.0.push(i),
            None => by.push((vec![i], h)),
        }
    }
    let mut out = vec![];
    for (of, _) in by {
        let n: usize = of.iter().map(|i| regions[*i].rows.len()).sum();
        if of.len() < 2 || of.len() == 2 && n > 800 || n > 60_000 {
            out.extend(of.into_iter().map(|i| Job::one(regions, i)));
            continue;
        }
        let mut all = regions[of[0]].clone();
        all.rows = of
            .iter()
            .flat_map(|i| regions[*i].rows.iter().cloned())
            .collect();
        all.id = format!("{} and {} like it", all.id, of.len() - 1);
        out.push(Job {
            work: effort(&all),
            of,
            all: Some(all),
            had: 0,
        });
    }
    out
}
fn rules_in(f: &Finding) -> usize {
    let rule = |s: &&FieldFinding| matches!(s.source, Source::Rule(_) | Source::RuleThenTyped(_));
    f.fields.iter().filter(rule).count()
}
/// Its rows are known and some column has a rule.
fn clear(f: &Finding) -> bool {
    f.rowset.is_some() && f.score.rows_found * 10 >= f.score.rows * 9 && rules_in(f) > 0
}
/// What was found for several lists as one, for each of them.
fn apart(regions: &[Region], of: &[usize], f: &Finding) -> Vec<Finding> {
    if of.len() == 1 {
        return vec![f.clone()];
    }
    let mut out: Vec<Finding> = of
        .iter()
        .map(|i| Finding {
            region: regions[*i].id.clone(),
            mistakes: vec![],
            ..f.clone()
        })
        .collect();
    let mut home: std::collections::HashMap<&str, usize> = Default::default();
    for (k, i) in of.iter().enumerate() {
        for c in regions[*i].rows.iter().flat_map(|r| &r.cells) {
            if !c.at.is_empty() {
                home.entry(&c.at).or_insert(k);
                if let Some((sheet, _)) = c.at.rsplit_once('!') {
                    home.entry(sheet).or_insert(k);
                }
            }
        }
    }
    for m in &f.mistakes {
        out[home.get(m.at.as_str()).copied().unwrap_or(0)]
            .mistakes
            .push(m.clone());
    }
    out
}
/// One line about a finished report.
fn told(f: &Finding, ms: u64, late: bool) -> String {
    format!(
        "{}: {} of {} columns have a rule, {} of {} rows found, {} s{}",
        f.region,
        rules_in(f),
        f.fields.len(),
        f.score.rows_found,
        f.score.rows,
        ms.div_ceil(1000),
        if late {
            ", stopped: its time was up"
        } else {
            ""
        }
    )
}

struct Answer<'a, 'd> {
    shape: Shape<'a, 'd>,
    /// Best rule per field, worked out on the shape's lines.
    best: Vec<Option<Cand>>,
    total: f32,
    /// The shape on every line, when it was solved on a part of them.
    whole: Option<Shape<'a, 'd>>,
}

pub fn region(db: &Db, raw: &Region, opts: &Opts) -> Finding {
    let mut reg = Reg::new(raw);
    say!(
        opts,
        "== {} : {} records, {} fields, day {:?}",
        raw.id,
        reg.n(),
        reg.f.len(),
        reg.day.map(|d| &reg.f[d].heading)
    );
    let mut out = Finding {
        region: raw.id.clone(),
        ..Default::default()
    };
    if reg.n() < 4 {
        out.fields = reg
            .f
            .iter()
            .map(|f| {
                plain_finding(
                    f,
                    Source::Unsure {
                        best: None,
                        why: "Too few rows to learn from.".into(),
                    },
                    0.0,
                )
            })
            .collect();
        return out;
    }
    let clock = Clock::new(opts.verbose);
    let mut hits = anchor::hits(db, &reg);
    let given = db.time.share(0.1, || names::given(db, &mut reg, &hits));
    if let Some((f, n)) = &given {
        say!(opts, "  names {} {:?}", reg.f[*f].heading, n);
        hits = anchor::hits(db, &reg);
    }
    if db.time.share(0.15, || names::pieces(db, &mut reg, &hits)) {
        hits = anchor::hits(db, &reg);
    }
    *db.near.write().unwrap() = anchor::near(db, &reg, &hits);
    clock.lap("hits");
    if opts.verbose {
        for (i, f) in reg.f.iter().enumerate() {
            let h: Vec<String> = hits
                .iter()
                .enumerate()
                .flat_map(|(t, h)| h.iter().filter(|x| x.0 == i).map(move |x| (t, x.1, x.2)))
                .take(6)
                .map(|(t, c, s)| format!("{}.{} {s:.2}", db.raw.tables[t].name, db.name(t, c)))
                .collect();
            eprintln!(
                "  field {:<18} {:?} dec {} filled {} distinct {} {:?} | {}",
                f.heading,
                f.is,
                f.dec,
                f.filled,
                f.distinct,
                f.known.as_ref().map(name_of),
                h.join(", ")
            );
        }
    }
    let cand = candidates(db, &reg, &hits);
    clock.lap("candidates");
    let anchors: Vec<Anchor> = db.time.share(0.35, || {
        par(cand.len(), |i| {
            // the likeliest is always tried
            (i == 0 || !db.time.late()).then(|| anchor(db, &reg, &hits, cand[i]))?
        })
        .into_iter()
        .flatten()
        .collect()
    });
    clock.lap("anchors");
    let n = reg.n() as f32;
    let mut order: Vec<(f32, usize)> = anchors
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let one = a.ties.iter().filter(|t| **t == 1).count() as f32 / n;
            let own = a.own(&reg);
            say!(
                opts,
                "  anchor {} bits {:.1} single {:.2} own {:.2} attrs {:?}",
                db.raw.tables[a.table].name,
                a.bits,
                one,
                own,
                a.attrs
                    .iter()
                    .map(|x| format!(
                        "{}={}.{}@{:.2}",
                        reg.f[x.f].heading,
                        a.frame.nodes[x.node].alias,
                        db.name(a.frame.nodes[x.node].table, x.col),
                        x.rate
                    ))
                    .collect::<Vec<_>>()
            );
            (
                if one >= 0.5 && own >= 0.9 {
                    a.bits * one * own
                } else {
                    0.0
                },
                i,
            )
        })
        .collect();
    order.sort_by(|a, b| b.0.total_cmp(&a.0));
    // of the tables that will not be looked at again only the way they are joined is needed
    let mut anchors = anchors;
    let best = order.first().map_or(0.0, |x| x.0);
    let going = |x: &(f32, usize)| x.0 > 0.0 && x.0 >= best * 0.35;
    for (_, x) in order.iter().enumerate().filter(|x| x.0 >= 6 || !going(x.1)) {
        anchors[x.1].frame.rows = vec![];
    }
    let open: Vec<usize> = (0..reg.f.len())
        .filter(|f| {
            let x = &reg.f[*f];
            // a name over a block belongs to the lines under it as much as a column does
            let own = !x.derived || Some(*f) != reg.day && x.is == Is::Text && x.distinct > 1;
            !x.helper && x.known.is_none() && own && special(&reg, *f).is_none()
        })
        .filter(|f| {
            // one column alone, while tuning
            let only = std::env::var("FIND_ONLY").ok().filter(|_| opts.verbose);
            only.is_none_or(|o| o.split(',').any(|o| reg.f[*f].heading.contains(o)))
        })
        .collect();
    let mut answers: Vec<Answer> = vec![];
    let top = order.first().map_or(0.0, |x| x.0);
    let mut shapes: Vec<(f64, Shape)> = vec![];
    let (began, room) = (db.time.ms(), db.time.left());
    for (q, i) in order
        .iter()
        .filter(|x| x.0 > 0.0 && x.0 >= top * 0.35)
        .take(6)
    {
        if !shapes.is_empty() && db.time.ms() - began > room / 4 {
            break;
        }
        if let Some(s) = rows::single(db, &reg, &anchors[*i]) {
            let f1 = 2.0 * s.found as f64 / (s.found + s.extra + reg.n()) as f64;
            if f1 < 0.2 && reg.day.is_some() {
                continue;
            }
            say!(
                opts,
                "  shape {} q {:.1} f1 {:.3} found {} extra {} daily {} day {:?} filter {}",
                s.rule.table,
                q,
                f1,
                s.found,
                s.extra,
                s.daily,
                s.rule
                    .day
                    .as_ref()
                    .map(|d| (explain::expr(&d.date, &s.rule.joins), d.window.clone())),
                explain::pred(&s.rule.filter, &s.rule.joins)
            );
            // the right rows say more than one more column that happens to agree
            // and rows that are right to the last one say it loudest: a posting made for every open day has the
            // day as a column of its own, and misses the days nobody posted
            let exact = if f1 >= 0.998 && reg.n() >= 60 && natural(&s.rule.filter) {
                12.0
            } else {
                0.0
            };
            shapes.push(((*q as f64 + exact) * (0.1 + 0.9 * f1.powi(3)), s));
        }
        clock.lap("shape");
    }
    shapes.sort_by(|a, b| b.0.total_cmp(&a.0));
    if let Some((_, s)) = shapes.into_iter().next() {
        // the rest may be needed to try many rows to a line
        let part = if s.sure { 0.9 } else { 0.55 };
        answers.push(
            db.time
                .share(part, || solve_all(db, &reg, s, &open, &hits, opts)),
        );
        clock.lap("columns");
    }
    // many rows to a line?
    let explained = |a: &Answer| {
        a.best
            .iter()
            .zip(0..)
            .filter(|(b, f)| open.contains(f) && b.as_ref().is_some_and(settled))
            .count()
    };
    if answers
        .first()
        .is_none_or(|a| explained(a) * 2 < open.len() || !a.shape.sure)
    {
        let numbers: Vec<usize> = open
            .iter()
            .copied()
            .filter(|f| reg.f[*f].is == Is::Number && reg.f[*f].distinct > 2)
            .take(9)
            .collect();
        let mut plans = rows::plans(db, &reg, &anchors, false);
        plans.truncate(48);
        clock.lap("plans");
        let mut tried: Vec<(f64, usize, Pred, Vec<Pred>)> = db.time.share(0.4, || {
            par(plans.len(), |i| {
                if db.time.late() {
                    return None;
                }
                rows::group_filter(db, &reg, &plans[i], &numbers)
                    .map(|(p, v, some)| (v + plans[i].quality * 0.5, i, p, some))
            })
            .into_iter()
            .flatten()
            .collect()
        });
        tried.sort_by(|a, b| b.0.total_cmp(&a.0));
        clock.lap("group filters");
        for (v, i, p, _) in tried.iter().take(4) {
            say!(
                opts,
                "  plan {} {:?} by {:?} value {:.1} filter {}",
                db.raw.tables[plans[*i].table].name,
                plans[*i].window,
                plans[*i]
                    .by
                    .iter()
                    .map(|b| &reg.f[b.0].heading)
                    .collect::<Vec<_>>(),
                v,
                explain::pred(p, &[])
            );
        }
        if let Some((_, i, p, some)) = tried.first() {
            let p = &rows::sieve(db, &reg, &plans[*i], p, some).unwrap_or(p.clone());
            if let Some(s) = rows::grouped(db, &reg, &plans[*i], p, 1200) {
                say!(opts, "  group found {} extra {}", s.found, s.extra);
                let mut a = solve_all(db, &reg, s, &open, &hits, opts);
                if reg.n() > 1200 {
                    a.whole = rows::grouped(db, &reg, &plans[*i], p, usize::MAX);
                }
                answers.push(a);
                clock.lap("group columns");
            }
        }
    }
    let best = answers
        .into_iter()
        .max_by(|a, b| a.total.total_cmp(&b.total));
    let mut out = finish(db, &reg, best, &hits, out, opts);
    crate::dated::say(db, &mut out);
    if let Some((f, n)) = given {
        // back to the words of the workbook
        if let Source::Rule(e) = &mut out.fields[f].source {
            let of = Box::new(std::mem::replace(e, Expr::ReportDate));
            *e = Expr::Map {
                of,
                pairs: n,
                otherwise: None,
            };
        }
    }
    out
}

fn solve_all<'a, 'd>(
    db: &'a Db<'d>,
    reg: &'a Reg<'a>,
    shape: Shape<'a, 'd>,
    open: &[usize],
    hits: &Hits,
    opts: &Opts,
) -> Answer<'a, 'd> {
    let clock = Clock::new(opts.verbose);
    // one line for a whole day, not one per person or place of that day
    let by_day = shape.group
        && shape.rule.group_by.len() == 1
        && (shape.rule.group_by[0] == Expr::ReportDate
            || shape
                .rule
                .day
                .as_ref()
                .is_some_and(|d| d.date == shape.rule.group_by[0]));
    // tables that can be reached by the report date alone
    let mut dates = vec![];
    if shape.daily {
        if let Some(df) = reg.day {
            for (t, h) in hits.iter().enumerate() {
                for (f, c, s) in h {
                    if *f == df && *s > 0.8 && by_day && rows::record_key(reg, &[]).is_some() {
                        dates.push((t, *c));
                    }
                }
            }
        }
    }
    let lab = Lab {
        db,
        reg,
        scope: shape.lab.scope.clone(),
        line: shape.lab.line.clone(),
        held: shape.lab.held.clone(),
    };
    let mut b = Bench::new(lab, shape.daily && !by_day, &dates, &shape.rule.group_by);
    b.timed = opts.verbose;
    b.picks = kids::picks(db, &b.sets, false);
    clock.lap("bench");
    say!(
        opts,
        "    {} nodes, {} sets, {} picks, {} nums, {} words",
        b.full.scope.frame.nodes.len(),
        b.sets.len(),
        b.picks.len(),
        b.nums.len(),
        b.words.len()
    );
    let mut best: Vec<Option<Cand>> = vec![None; reg.f.len()];
    let all = vec![true; b.full.line.len()];
    let mut sums: Option<Vec<kids::KidSet>> = None;
    for pass in 0..3 {
        if pass == 1 {
            b.again = true;
            b.picks = kids::picks(db, &b.sets, true)
                .into_iter()
                .filter(|p| p.filter != Pred::True && p.cost < 26.0)
                .take(700)
                .collect();
        }
        let mut level = 0.0;
        if pass == 2 {
            // how often this workbook is wrong shows in the columns whose rule is right; one that does
            // clearly worse has a better rule somewhere
            let mut r: Vec<f64> = best
                .iter()
                .flatten()
                .filter(|c| settled(c))
                .map(|c| c.fit.all())
                .collect();
            r.sort_by(|a, b| a.total_cmp(b));
            if r.len() < 3 {
                break;
            }
            level = r[r.len() / 2];
            b.picks = kids::picks(db, &b.sets, false);
            b.bar = level - 0.005;
            b.again = false;
        }
        for (at, &f) in open.iter().enumerate() {
            // every column gets its share of the time, twice over while others need less
            if pass > 0 && db.time.late() {
                break;
            }
            let more = open[at + 1..]
                .iter()
                .filter(|f| !best[**f].as_ref().is_some_and(settled))
                .count();
            let slice = match db.time.left() {
                u64::MAX => u64::MAX,
                l => l / (more as u64 + 1) * if more > 0 { 2 } else { 1 },
            };
            let done = best[f].as_ref().is_some_and(settled);
            let below = |c: &Cand| {
                let n = (c.fit.n + c.fit.held_n) as f64;
                c.fit.all() < level - 0.008 && (level - c.fit.all()) * n >= 3.0
            };
            if done && !(pass == 2 && best[f].as_ref().is_some_and(below)) || !done && pass == 2 {
                continue;
            }
            let mut c = None;
            let own = match &best[f] {
                Some(x) if done => b.without(&x.expr),
                _ => vec![],
            };
            db.time.within(slice, || {
                if pass > 0 && reg.f[f].is == Is::Number {
                    let s =
                        sums.get_or_insert_with(|| kids::running(db, &b.small.scope, &shape.rule));
                    let mut w = Watch::new(b.timed);
                    c = b.solve_running(f, s);
                    w.lap("running");
                }
                if pass > 0 && reg.f[f].is == Is::Number && !c.as_ref().is_some_and(settled) {
                    if let Some(d) = b.periods(f, &ruled(&best, f)) {
                        better(&mut c, d);
                    }
                }
                if !c.as_ref().is_some_and(settled) || pass == 2 {
                    if let Some(d) = b.solve(f, all.clone(), pass) {
                        better(&mut c, d);
                    }
                }
            });
            b.nums.extend(own);
            if let Some(c) = c {
                if settled(&c) && !done {
                    b.learn(&c);
                }
                better(&mut best[f], c);
            }
            clock.lap(&format!(
                "pass {pass} {} : {}",
                reg.f[f].heading,
                best[f].as_ref().map_or("-".into(), |c| format!(
                    "{:.3} {:.3} cost {:.0} | {}",
                    c.fit.rate(),
                    c.fit.held(),
                    c.cost,
                    explain::expr(&c.expr, &[])
                ))
            ));
        }
    }
    let on_time = !db.time.late();
    // a condition the neighbours have may be missed where few rows tell
    b.share(open, &mut best);
    // ways of working change on a date
    let mut news = false;
    for &f in open.iter().filter(|_| on_time) {
        if let Some(old) = best[f].clone().filter(|c| !settled(c) && c.fit.all() > 0.3) {
            if let Some(c) = b.turned(f, &old).filter(settled) {
                b.learn(&c);
                best[f] = Some(c);
                news = true;
                clock.lap(&format!("turned {}", reg.f[f].heading));
            }
        }
    }
    if news {
        let s = kids::running(db, &b.small.scope, &shape.rule);
        for &f in open {
            if reg.f[f].is == Is::Number && !best[f].as_ref().is_some_and(settled) {
                if let Some(c) = b.solve_running(f, &s) {
                    better(&mut best[f], c);
                }
                if let Some(c) = b.periods(f, &ruled(&best, f)) {
                    better(&mut best[f], c);
                }
            }
        }
    }
    if opts.verbose {
        let mut t = SPENT.lock().unwrap();
        t.sort_by(|a, b| b.1.total_cmp(&a.1));
        eprintln!(
            "    spent {:?}",
            t.iter()
                .map(|x| format!("{} {:.1}", x.0, x.1))
                .collect::<Vec<_>>()
        );
        t.clear();
    }
    let covered = b.full.line.len() as f32 / reg.n().min(1200) as f32;
    let total = best
        .iter()
        .flatten()
        .map(|c| c.worth().max(0.0) / (c.fit.n.max(1) as f32))
        .sum::<f32>()
        * covered.min(1.0);
    Answer {
        shape,
        best,
        total,
        whole: None,
    }
}

/// The rules that hold for the other columns.
fn ruled(best: &[Option<Cand>], but: usize) -> Vec<(Expr, f32)> {
    let mut v: Vec<(Expr, f32)> = vec![];
    for c in best
        .iter()
        .enumerate()
        .filter(|b| b.0 != but)
        .filter_map(|b| b.1.as_ref())
    {
        if settled(c) && !v.iter().any(|x| x.0 == c.expr) {
            v.push((c.expr.clone(), c.cost));
        }
    }
    v.truncate(16);
    v
}

fn plain_finding(f: &Fld, source: Source, confidence: f64) -> FieldFinding {
    let explain = match &source {
        Source::Formula(_) => {
            "Worked out in the workbook from its other columns; the formula stays.".into()
        }
        Source::Blank => "Always empty.".into(),
        Source::Constant(v) => format!("Always {}.", show(v)),
        Source::RunningNumber { restart } => match restart {
            Some(f) => format!("Counts 1, 2, 3 down the sheet, starting again with every {f}."),
            None => "Counts 1, 2, 3 down the sheet.".into(),
        },
        Source::Typed { why } => why.clone(),
        _ => String::new(),
    };
    let n = f.filled;
    FieldFinding {
        heading: f.heading.clone(),
        source,
        confidence,
        score: Score {
            cells: n,
            matched: n,
            ..Default::default()
        },
        explain,
    }
}

/// No rule was found for a column. People are told to type it only when every place was looked at and the
/// values look like the work of a hand; else what stood in the way is said.
fn nothing(db: &Db, reg: &Reg, i: usize, hits: &Hits, rows_known: bool) -> Source {
    let f = &reg.f[i];
    let unsure = |why: &str| Source::Unsure {
        best: None,
        why: why.into(),
    };
    if !rows_known {
        return unsure(
            "Which rows this report has was not found, so nothing can be said of this column yet.",
        );
    }
    if db.time.late() {
        return unsure(
            "The search ran out of time before this column was done. Give it more minutes.",
        );
    }
    let typed = |why: &str| Source::Typed { why: why.into() };
    let n = reg.n().max(1);
    if f.filled * 10 < n * 7 {
        return typed(
            "Typed by people: many lines are empty, and nothing in the database gives the others.",
        );
    }
    match f.is {
        Is::Text => {
            // a remark, a slip number: words the database has never seen
            let known = hits
                .iter()
                .enumerate()
                .flat_map(|(t, h)| h.iter().map(move |h| (t, h)))
                .filter(|(_, h)| h.0 == i && h.2 >= 0.6 && f.distinct >= 5)
                .max_by(|a, b| (a.1).2.total_cmp(&(b.1).2));
            if let Some((t, h)) = known {
                return unsure(&format!(
                    "Its words are in {} of {}, but which one belongs to a line was not found.",
                    db.name(t, h.1),
                    db.raw.tables[t].name
                ));
            }
            let y: Vec<String> = f.y.iter().filter(|v| !v.is_blank()).map(show).collect();
            let clock = |s: &str| {
                let b = s.as_bytes();
                b.len() >= 4 && b.len() <= 11 && b[0].is_ascii_digit() && s.contains(':')
            };
            if y.iter().filter(|s| clock(s)).count() * 10 > y.len() * 9 {
                return unsure("These are times of day. No rule for them was found; the database may have them.");
            }
            typed("Typed by people: nothing in the database gives these values.")
        }
        Is::Date => {
            unsure("No date of the database fits. It may be typed, or follow from a rule that was not found.")
        }
        Is::Number => {
            let mut some: Set<Key> = Set::default();
            let (mut round, mut all) = (0, 0);
            for x in f.y.iter().filter_map(number).filter(|x| *x != 0.0) {
                some.insert(num_key(x));
                all += 1;
                round += (x % 5.0 == 0.0) as usize;
            }
            if some.len() <= 5 || round * 10 > all * 9 && some.len() < 60 {
                return typed("Typed by people: no column, total or calculation in the database gives these numbers.");
            }
            unsure(
                "No column, total or calculation that was tried gives these numbers. They may be typed, or \
                 worked out in a way that was not found: ask who fills them in.",
            )
        }
    }
}
/// Columns that need no database: always the same word, or a count down the sheet.
fn special(reg: &Reg, f: usize) -> Option<Source> {
    let fl = &reg.f[f];
    let n = reg.n();
    if fl.filled * 10 >= n * 9 && fl.is != Is::Date {
        let mut c: Map<Key, usize> = Map::default();
        fl.keys
            .iter()
            .filter(|k| **k != BLANK)
            .for_each(|k| *c.entry(*k).or_default() += 1);
        let (k, m) = c.into_iter().max_by_key(|x| x.1).unwrap();
        if m * 100 >= fl.filled * 98 {
            let i = fl.keys.iter().position(|x| *x == k).unwrap();
            return Some(Source::Constant(fl.y[i].clone()));
        }
    }
    if fl.is == Is::Number && fl.dec == 0 && fl.filled * 10 >= n * 9 && n > 5 {
        let y: Vec<Option<f64>> = fl.y.iter().map(number).collect();
        let (mut up, mut ones) = (0, vec![]);
        for i in 0..n {
            if y[i] == Some(1.0) {
                ones.push(i);
            }
            if i > 0 && y[i].is_some() && (y[i] == y[i - 1].map(|p| p + 1.0) || y[i] == Some(1.0)) {
                up += 1;
            }
        }
        if up * 100 >= (n - 1) * 93 && ones.len() * 3 < n && y[..n.min(3)].contains(&Some(1.0)) {
            // where it starts again, which field changes?
            let starts: Vec<usize> = ones.iter().copied().filter(|i| *i > 0).collect();
            let restart = if starts.is_empty() {
                None
            } else {
                let by = |g: &dyn Fn(usize) -> Key| {
                    let changes = (1..n).filter(|i| g(*i) != g(*i - 1)).count();
                    let hit = starts.iter().filter(|i| g(**i) != g(**i - 1)).count();
                    hit * 10 >= starts.len() * 9 && changes * 10 <= starts.len() * 12 + 10
                };
                let mut o: Vec<usize> = (0..reg.f.len())
                    .filter(|i| *i != f && reg.f[*i].distinct > 1 && !reg.f[*i].helper)
                    .collect();
                o.sort_by_key(|i| (!reg.f[*i].derived, *i));
                o.into_iter()
                    .find(|i| by(&|r| reg.f[*i].keys[r]))
                    .map(|i| reg.f[i].heading.clone())
                    .or_else(|| by(&|r| text_key(reg.sheet(r))).then(|| "sheet".to_string()))
            };
            return Some(Source::RunningNumber { restart });
        }
    }
    None
}

/// Agreement beyond what shuffled rows would give.
fn beyond_chance(fl: &Fld, x: &[Value], line: &[usize], fit: &Fit) -> f64 {
    let n = x.len().max(1) as f64;
    let mut a: Map<Key, f64> = Map::default();
    let mut b: Map<Key, f64> = Map::default();
    for (i, v) in x.iter().enumerate() {
        *a.entry(key(v)).or_default() += 1.0 / n;
        *b.entry(fl.keys[line[i]]).or_default() += 1.0 / n;
    }
    let p: f64 = a.iter().map(|(k, p)| p * b.get(k).unwrap_or(&0.0)).sum();
    if p >= 0.999 {
        return 0.0;
    }
    ((fit.all() - p) / (1.0 - p)).clamp(-1.0, 1.0)
}

fn finish(
    db: &Db,
    reg: &Reg,
    best: Option<Answer>,
    hits: &Hits,
    mut out: Finding,
    opts: &Opts,
) -> Finding {
    let n = reg.n();
    let Some(mut a) = best else {
        for (i, f) in reg.f.iter().enumerate().filter(|x| !x.1.helper) {
            let known = f.known.clone().or_else(|| special(reg, i));
            let sure = if f.known.is_some() {
                0.99
            } else if known.is_some() {
                0.6
            } else {
                0.0
            };
            let s = known.unwrap_or_else(|| nothing(db, reg, i, hits, false));
            out.fields.push(plain_finding(f, s, sure));
        }
        out.score.rows = n;
        return out;
    };
    let own = a.shape.by.clone();
    let mut chosen: Vec<Mistake> = vec![];
    for (k, f) in own.iter().enumerate() {
        let Some((p, m)) = picked(reg, a.whole.as_ref().unwrap_or(&a.shape), k, *f) else {
            continue;
        };
        for s in [Some(&mut a.shape), a.whole.as_mut()].into_iter().flatten() {
            let listed: std::collections::HashSet<Key> = reg.f[*f].keys.iter().copied().collect();
            s.missing.retain(|x| listed.contains(&key(&x.0[*f])));
            s.extra = s.missing.len();
            s.sure = s.found * 100 >= n * 93 && s.extra * 100 <= s.found * 6;
            s.rule.filter = and(vec![s.rule.filter.clone(), p.clone()]);
        }
        chosen.push(m);
    }
    // which rows a report has comes first: figures beside the wrong rows prove nothing
    let f1 = 2.0 * a.shape.found as f64 / (a.shape.found + a.shape.extra + n) as f64;
    // rows picked by hand from a table that has them all are known too, though no rule picks them
    // unless the row was chosen by the one number it is then said to explain
    let told_by = a
        .best
        .iter()
        .zip(&reg.f)
        .filter(|(c, _)| c.as_ref().is_some_and(settled))
        .map(|(_, f)| {
            if f.is == Is::Text && f.distinct > 3 {
                2
            } else {
                1
            }
        })
        .sum::<usize>();
    let one_each = !a.shape.daily && !a.shape.group && a.shape.found * 100 >= n * 95 && told_by > 1;
    let rows_known = a.shape.sure || f1 >= 0.8 || one_each;
    // how right the rules of this workbook usually are: the rest of it is slips of people
    let mut r: Vec<f64> = a
        .best
        .iter()
        .flatten()
        .filter(|c| settled(c) && c.worth() > 60.0)
        .map(|c| c.fit.all())
        .collect();
    r.sort_by(|a, b| a.total_cmp(b));
    let usual = if r.len() >= 3 { r[r.len() / 2] } else { 0.0 };
    let mut rules: Vec<Expr> = vec![];
    let mut shown: Vec<(usize, Expr, f64)> = vec![];
    if let Some(d) = reg.day.filter(|_| a.shape.group || a.shape.daily) {
        // the lines were found by it
        if let Some(c) = &mut a.best[d] {
            c.expr = Expr::ReportDate;
        }
    }
    for (i, f) in reg.f.iter().enumerate().filter(|x| !x.1.helper) {
        if let Some(s) = f.known.clone().or_else(|| special(reg, i)) {
            out.fields.push(plain_finding(f, s, 0.98));
            continue;
        }
        // a name over a block with a rule goes on like any column
        let ruled = a.best[i]
            .as_ref()
            .is_some_and(|c| settled(c) && f.is == Is::Text);
        if f.derived && !ruled {
            let day = Some(i) == reg.day;
            let mut ff = plain_finding(f, Source::Rule(Expr::ReportDate), 0.98);
            ff.explain = "The report date.".into();
            if !day {
                ff.source = Source::Unsure {
                    best: None,
                    why: "Taken from the layout of the sheet.".into(),
                };
                ff.confidence = 0.0;
                ff.explain = "Taken from the layout of the sheet.".into();
            }
            out.fields.push(ff);
            continue;
        }
        let Some(c) = a.best[i].take() else {
            let s = nothing(db, reg, i, hits, rows_known);
            let sure = if matches!(s, Source::Typed { .. }) {
                0.8
            } else {
                0.0
            };
            out.fields.push(plain_finding(f, s, sure));
            continue;
        };
        let x = a.shape.lab.scope.eval(db, &c.expr);
        let k = beyond_chance(f, &x, &a.shape.lab.line, &c.fit);
        let all = c.fit.all();
        let held = if c.fit.held_n >= 5 { c.fit.held() } else { all };
        let words = explain::expr(&c.expr, &a.shape.lab.scope.frame.joins_for(&used(&c.expr)));
        let few = c.fit.distinct < 3;
        let lines = c.fit.n + c.fit.held_n;
        let score = Score {
            cells: c.fit.n,
            matched: c.fit.m,
            held_cells: c.fit.held_n,
            held_matched: c.fit.held_m,
            ..Default::default()
        };
        let (source, confidence, text) = if rows_known
            && all >= 0.75
            && all < usual - 0.035
            && k > 0.35
            && c.worth() > 0.0
            && !(all < 0.9 && plain(&c.expr))
        {
            let why = format!(
                "The nearest thing in the database, {words}, is right on {:.0}% of the rows, while the other \
                 columns of this report are right on {:.0}%: something is missing in it.",
                all * 100.0,
                usual * 100.0
            );
            (
                Source::Unsure {
                    best: Some(c.expr.clone()),
                    why: why.clone(),
                },
                all * 0.5,
                why,
            )
        } else if !rows_known && all >= 0.5 && k > 0.35 {
            let why =
                format!("Looks like {words}, but which rows this report has is not clear yet.");
            (
                Source::Unsure {
                    best: Some(c.expr.clone()),
                    why: why.clone(),
                },
                all * 0.5,
                why,
            )
        } else if all >= 0.90
            && held >= 0.88
            && k >= 0.8
            && c.worth() > 25.0
            && lines >= 8
            && !(few && k < 0.95)
        {
            let conf = (0.5 * (all + held)).min(1.0 - 1.0 / (c.fit.held_n as f64 + 3.0))
                - if few { 0.05 } else { 0.0 };
            (Source::Rule(c.expr.clone()), conf, format!("From the database: {words}. Right on {:.1}% of the rows, and on {:.1}% of the latest dates, which were kept aside.", all * 100.0, held * 100.0))
        } else if all >= 0.75
            && held >= 0.7
            && k >= 0.7
            && c.fit.distinct >= 8
            && c.worth() > 60.0
            && f.is != Is::Date
            && !adds_up(&c.expr)
        {
            (Source::RuleThenTyped(c.expr.clone()), 0.5 * (all + held), format!("The database gives a first value, {words}; people change it on about {:.0}% of the rows.", (1.0 - all) * 100.0))
        } else if all >= 0.5 && k > 0.35 && c.worth() > 0.0 {
            let why = if all > 0.95 {
                format!("The database gives {words}, but the values differ too little to tell a rule from luck.")
            } else {
                format!("The nearest thing in the database, {words}, is right on only {:.0}% of the rows.", all * 100.0)
            };
            (
                Source::Unsure {
                    best: Some(c.expr.clone()),
                    why: why.clone(),
                },
                all * 0.5,
                format!("Not certain. {why}"),
            )
        } else {
            match nothing(db, reg, i, hits, rows_known) {
                Source::Typed { why } => (Source::Typed { why: why.clone() }, 0.8, why),
                Source::Unsure { why, .. } => {
                    let best = None;
                    let text = why.clone();
                    (Source::Unsure { best, why }, 0.0, text)
                }
                s => (s, 0.0, String::new()),
            }
        };
        let (source, confidence, text) = match (source, seldom(reg, &a.shape.lab, i, &c.expr, &x)) {
            (Source::Rule(e), Some(why)) => {
                let best = Some(e);
                let w = why.clone();
                (Source::Unsure { best, why }, confidence * 0.5, w)
            }
            (s, _) => (s, confidence, text),
        };
        say!(
            opts,
            "  => {:<20} {:<12} all {:.3} held {:.3} k {:.2} d {} w {:.0} | {}",
            f.heading,
            name_of(&source),
            all,
            held,
            k,
            c.fit.distinct,
            c.worth(),
            words
        );
        if matches!(source, Source::Rule(_) | Source::RuleThenTyped(_)) {
            rules.push(c.expr.clone());
        }
        if matches!(source, Source::Rule(_)) && all >= 0.93 && held >= 0.92 && k >= 0.85 {
            shown.push((i, c.expr.clone(), all));
        }
        out.fields.push(FieldFinding {
            heading: f.heading.clone(),
            source,
            confidence,
            score,
            explain: text,
        });
    }
    if let Some((p, left)) = at_rest(db, reg, &a.shape, &shown) {
        for s in [Some(&mut a.shape), a.whole.as_mut()].into_iter().flatten() {
            s.rule.filter = and(vec![s.rule.filter.clone(), p.clone()]);
            s.extra = left;
        }
    }
    chosen.extend(by_hand(db, reg, &a.shape.rule));
    // every lookup the columns use joins the rule; in a grouped report plain columns become part of the key
    let mut rule = a.shape.rule.clone();
    let mut need = vec![];
    rules.iter().for_each(|e| aliases(e, &mut need));
    pred_aliases(&rule.filter, &mut need);
    rule.day.iter().for_each(|d| aliases(&d.date, &mut need));
    rule.group_by.iter().for_each(|e| aliases(e, &mut need));
    rule.joins = a.shape.lab.scope.frame.joins_for(&need);
    if let Some(g) = a.shape.lab.scope.group.as_ref().filter(|_| a.shape.group) {
        let mut cols = vec![];
        rules.iter().for_each(|e| plain_cols(e, &mut cols));
        // a column that differs inside a line would tear the line apart: its first row speaks for it
        let rows = Scope {
            frame: g.frame.clone(),
            group: None,
        };
        let loose: Vec<Expr> = cols
            .into_iter()
            .filter(|c| {
                if rule.group_by.contains(c) {
                    return false;
                }
                let k: Vec<Key> = rows.eval(db, c).iter().map(raw_key).collect();
                let same = (0..a.shape.lab.line.len()).all(|i| {
                    let r = g.of(i);
                    r.clone().all(|j| k[j] == k[r.start])
                });
                if same {
                    rule.group_by.push(c.clone());
                }
                !same
            })
            .collect();
        for f in &mut out.fields {
            if let Source::Rule(e) | Source::RuleThenTyped(e) = &mut f.source {
                first_of(e, &loose);
            }
        }
    }
    out.score = Score {
        rows: n,
        rows_found: a.shape.found,
        rows_extra: a.shape.extra,
        ..Default::default()
    };
    if a.shape.sure || a.shape.found * 10 >= n * 6 {
        out.rowset = Some(rule);
    }
    say!(
        opts,
        "  rows found {}/{} extra {} | {}",
        a.shape.found,
        n,
        a.shape.extra,
        explain::pred(&a.shape.rule.filter, &a.shape.rule.joins)
    );
    // a rule clearly less right than its neighbours is not quite the rule: only plain slips are told by it
    let mut r: Vec<f64> = shown.iter().map(|s| s.2).collect();
    r.sort_by(|a, b| a.total_cmp(b));
    let level = r.get(r.len() / 2).copied().unwrap_or(1.0);
    // the rules were found on some of the lines; what is wrong shows on all of them
    let mut whole = a.whole.take().unwrap_or(a.shape);
    reseat(db, reg, &mut whole, &shown);
    out.score.rows_found = out.score.rows_found.max(whole.found);
    out.score.rows_extra = out.score.rows_extra.min(whole.extra);
    let done = wrong_lines(db, reg, &whole, &shown, &mut out);
    // figures beside the wrong rows are no mistakes
    if whole.sure || !whole.group && !whole.daily {
        wrong_cells(db, reg, &whole, &shown, level - 0.012, &done, &mut out);
    }
    wrong_rows(reg, &whole, &done, &mut out);
    crate::sift::sift(reg, shown.len(), &mut out.mistakes);
    out.mistakes.extend(chosen);
    out
}
/// The word a rule gives where it finds nothing else.
fn fallback(e: &Expr) -> Option<&Value> {
    let last = match e {
        Expr::Case { otherwise, .. } => otherwise,
        Expr::Map { otherwise, .. } => otherwise.as_ref()?,
        Expr::Call {
            f: Func::Coalesce,
            args,
        } => args.last()?,
        Expr::Call { f, args } if matches!(f, Func::Trim | Func::Upper | Func::Lower) => {
            return fallback(args.first()?)
        }
        _ => return None,
    };
    match last {
        Expr::Const(v @ Value::Text(t)) if !t.trim().is_empty() => Some(v),
        e => fallback(e),
    }
}
/// A word for all other cases that the latest dates hardly show, or show beside blanks, may have fallen out of
/// use: it is not said as if it were sure.
fn seldom(reg: &Reg, lab: &Lab, f: usize, e: &Expr, x: &[Value]) -> Option<String> {
    let word = key(fallback(e)?);
    let given: Vec<usize> = (0..x.len()).filter(|i| key(&x[*i]) == word).collect();
    let right = |v: &[usize]| {
        v.iter()
            .filter(|i| reg.f[f].keys[lab.line[**i]] == word)
            .count()
    };
    let late: Vec<usize> = given.iter().copied().filter(|i| lab.held[*i]).collect();
    // a rule that never needs it stands on its other cases
    let kept = lab.held.iter().filter(|h| **h).count();
    if given.is_empty() || kept < 5 {
        return None;
    }
    let bad = right(&given) * 10 < given.len() * 9 || right(&late) * 10 < late.len() * 9;
    if late.len() >= 3 && !bad {
        return None;
    }
    let word = show(fallback(e)?);
    Some(if bad {
        format!("Where nothing else is found the rule says {word}, but the workbook often has something else there, or nothing.")
    } else {
        format!("Where nothing else is found the rule says {word}, which the latest dates hardly show: ask whether it is still written.")
    })
}
/// The lookups of a frame for other rows and days of the same table.
fn like(db: &Db, old: &Frame, rows: Vec<u32>, days: Vec<chrono::NaiveDate>) -> Option<Frame> {
    if old.nodes.iter().skip(1).any(|n| n.link.is_none()) {
        return None;
    }
    let days = days.into_iter().map(Some).collect();
    let mut frame = Frame::new("row", old.nodes[0].table, rows, days);
    for n in &old.nodes[1..] {
        frame.follow(db, n.parent, n.link.as_ref().unwrap());
    }
    let same = frame.nodes.len() == old.nodes.len()
        && frame
            .nodes
            .iter()
            .zip(&old.nodes)
            .all(|(a, b)| a.alias == b.alias);
    same.then_some(frame)
}
/// A list of the same people or things every day leaves out those with nothing to show for the day: the
/// condition that a total is there, and how many lines are still too many with it.
fn at_rest(db: &Db, reg: &Reg, s: &Shape, shown: &[(usize, Expr, f64)]) -> Option<(Pred, usize)> {
    if s.group || !s.daily || s.extra < 3 {
        return None;
    }
    let old = &s.lab.scope.frame;
    let there: std::collections::HashSet<(u32, chrono::NaiveDate)> = (0..old.n)
        .filter_map(|i| Some((old.rows[0][i], old.day[i]?)))
        .collect();
    let days: std::collections::BTreeSet<chrono::NaiveDate> =
        reg.d.iter().flatten().copied().collect();
    let n = db.rows(old.nodes[0].table);
    // a sample of the days when there are many
    let step = (n * days.len()).div_ceil(400_000).max(1);
    let days: Vec<chrono::NaiveDate> = days.into_iter().step_by(step).collect();
    if n * days.len() > 800_000 {
        return None;
    }
    let (rows, day): (Vec<u32>, Vec<chrono::NaiveDate>) = days
        .iter()
        .flat_map(|d| (0..n as u32).map(move |r| (r, *d)))
        .unzip();
    let all = Scope {
        frame: like(db, old, rows.clone(), day.clone())?,
        group: None,
    };
    let ok = all.test(db, &s.rule.filter);
    let (rows, day): (Vec<u32>, Vec<chrono::NaiveDate>) = rows
        .into_iter()
        .zip(day)
        .zip(ok)
        .filter(|(x, ok)| *ok && !there.contains(x))
        .map(|x| x.0)
        .unzip();
    if rows.len() < 3 {
        return None;
    }
    let extra = Scope {
        frame: like(db, old, rows, day)?,
        group: None,
    };
    let empty = |s: &Scope, e: &Expr| s.eval(db, e).iter().filter(|v| v.is_blank()).count();
    shown
        .iter()
        .filter_map(|(_, e, _)| {
            // the total itself, before an empty one is made 0
            let e = match e {
                Expr::Call {
                    f: Func::Coalesce,
                    args,
                } => args.first()?,
                e => e,
            };
            if !matches!(e, Expr::Agg { over: Some(_), .. }) {
                return None;
            }
            let rest = extra.frame.n - empty(&extra, e);
            let lost = empty(&s.lab.scope, e);
            (rest * 20 <= extra.frame.n && lost * 200 <= old.n).then(|| {
                let p = Pred::Not(Box::new(Pred::Blank(Box::new(e.clone()))));
                (p, rest * step)
            })
        })
        .min_by_key(|x| x.1)
}
/// Rows that nothing in the data picks but their own names: somebody keeps that list, and it will change.
fn by_hand(db: &Db, reg: &Reg, rule: &RowRule) -> Option<Mistake> {
    let t = db.raw.tables.iter().position(|t| t.name == rule.table)?;
    let parts = match &rule.filter {
        Pred::All(v) => v.clone(),
        p => vec![p.clone()],
    };
    parts.iter().find_map(|p| {
        let Pred::In { of, values } = p else {
            return None;
        };
        let Expr::Col { alias, column } = &**of else {
            return None;
        };
        let c = (0..db.width(t)).find(|c| db.name(t, *c) == column)?;
        let more = db.rows(t).saturating_sub(values.len());
        if alias != "row" || values.len() < 3 || more == 0 || db.distinct(t, c) < db.rows(t) {
            return None;
        }
        Some(Mistake {
            at: reg.sheet(0).to_string(),
            heading: String::new(),
            in_book: Value::Null,
            expected: Value::Null,
            kind: MistakeKind::Other,
            explain: format!(
                "The list always shows the same {} of the {} in {} of the database, and nothing there tells why. \
                 Who decides who is on it? A new one will not appear by itself.",
                values.len(),
                values.len() + more,
                rule.table
            ),
            confidence: 0.7,
        })
    })
}
/// People, places or things the database has rows for and the workbook never names, though it goes on naming
/// the same others: they were picked by somebody. The rows then keep to those named, and the rest is asked.
fn picked(reg: &Reg, s: &Shape, k: usize, f: usize) -> Option<(Pred, Mistake)> {
    let mut named: std::collections::BTreeMap<Key, (usize, usize)> = Default::default();
    for r in (0..reg.n()).filter(|r| reg.f[f].keys[*r] != BLANK) {
        named.entry(reg.f[f].keys[r]).or_insert((0, r)).0 += 1;
    }
    let mut others: std::collections::BTreeMap<Key, (usize, &Value)> = Default::default();
    for (v, _) in &s.missing {
        let key = key(&v[f]);
        if key != BLANK && !named.contains_key(&key) {
            others.entry(key).or_insert((0, &v[f])).0 += 1;
        }
    }
    // one that comes once may be a line somebody deleted
    let often = others.values().any(|x| x.0 >= 3);
    let mut times: Vec<usize> = named.values().map(|x| x.0).collect();
    times.sort_unstable();
    let steady = times.get(times.len() / 4).is_some_and(|t| *t >= 3);
    if !often || !steady || named.len() > 200 {
        return None;
    }
    let mut most: Vec<(usize, &Value)> = others.into_values().collect();
    most.sort_by_key(|x| std::cmp::Reverse(x.0));
    let some: Vec<String> = most.iter().take(4).map(|x| show(x.1)).collect();
    let heading = reg.f[f].heading.clone();
    let m = Mistake {
        at: reg.sheet(0).to_string(),
        heading: heading.clone(),
        in_book: Value::Null,
        expected: Value::Null,
        kind: MistakeKind::Other,
        explain: format!(
            "The database has rows for {} more under {heading} that this list never names ({}{}). Are they left \
             out on purpose? Until that is answered only the {} it names are filled in.",
            most.len(),
            some.join(", "),
            if most.len() > 4 { ", ..." } else { "" },
            named.len()
        ),
        confidence: 0.7,
    };
    let values = named.values().map(|x| reg.f[f].y[x.1].clone()).collect();
    let of = Box::new(s.rule.group_by.get(k)?.clone());
    Some((Pred::In { of, values }, m))
}
/// A condition a person would set for the rows of a list: no sums in it, and no day that must be the report date,
/// which is a list of that day's rows in disguise.
fn natural(p: &Pred) -> bool {
    fn sums(e: &Expr) -> bool {
        match e {
            Expr::Agg { .. } => true,
            Expr::Call { args, .. } => args.iter().any(sums),
            Expr::Case { when, otherwise } => {
                when.iter().any(|w| sums(&w.1) || !natural(&w.0)) || sums(otherwise)
            }
            Expr::Map { of, .. } => sums(of),
            _ => false,
        }
    }
    match p {
        Pred::All(v) | Pred::Any(v) => v.iter().all(natural),
        Pred::Not(p) => natural(p),
        Pred::Cmp { left, op, right } => {
            !(sums(left) || sums(right) || *op == Op::Eq && **right == Expr::ReportDate)
        }
        Pred::In { of, .. }
        | Pred::Blank(of)
        | Pred::StartsWith { of, .. }
        | Pred::Contains { of, .. } => !sums(of),
        Pred::True => true,
        Pred::Exists(..) => false,
    }
}
/// A column of the row or of a lookup, at most written another way: what people correct by hand.
fn plain(e: &Expr) -> bool {
    match e {
        Expr::Col { .. } => true,
        Expr::Call { args, .. } => {
            args.iter().any(plain) && args.iter().all(|a| plain(a) || matches!(a, Expr::Const(_)))
        }
        _ => false,
    }
}
/// A total that is often off lacks a condition; it is not a figure people correct by hand.
fn adds_up(e: &Expr) -> bool {
    match e {
        Expr::Agg { f, of, .. } => !matches!(f, AggFunc::First | AggFunc::Last) || adds_up(of),
        Expr::Call { args, .. } => args.iter().any(adds_up),
        Expr::Case { when, otherwise } => when.iter().any(|w| adds_up(&w.1)) || adds_up(otherwise),
        Expr::Map { of, .. } => adds_up(of),
        _ => false,
    }
}
fn used(e: &Expr) -> Vec<String> {
    let mut v = vec![];
    aliases(e, &mut v);
    v
}
pub fn name_of(s: &Source) -> &'static str {
    match s {
        Source::Rule(_) => "rule",
        Source::Formula(_) => "formula",
        Source::RuleThenTyped(_) => "rule+typed",
        Source::Typed { .. } => "typed",
        Source::Constant(_) => "constant",
        Source::RunningNumber { .. } => "running",
        Source::Blank => "blank",
        Source::Unsure { .. } => "unsure",
    }
}
/// A key that tells two times of one day apart.
fn raw_key(v: &Value) -> Key {
    match v {
        Value::DateTime(t) => text_key(&t.to_string()),
        v => key(v),
    }
}
/// These columns, read outside a fold, become "of the first row".
fn first_of(e: &mut Expr, loose: &[Expr]) {
    if loose.contains(e) {
        *e = Expr::Agg {
            f: AggFunc::First,
            of: Box::new(e.clone()),
            filter: Pred::True,
            over: None,
        };
        return;
    }
    fn pred(p: &mut Pred, loose: &[Expr]) {
        match p {
            Pred::True => {}
            Pred::All(v) | Pred::Any(v) => v.iter_mut().for_each(|p| pred(p, loose)),
            Pred::Not(p) => pred(p, loose),
            Pred::Cmp { left, right, .. } => {
                first_of(left, loose);
                first_of(right, loose)
            }
            Pred::In { of, .. } | Pred::StartsWith { of, .. } | Pred::Contains { of, .. } => {
                first_of(of, loose)
            }
            Pred::Blank(e) => first_of(e, loose),
            Pred::Exists(o, _) => o.on.iter_mut().for_each(|x| first_of(&mut x.1, loose)),
        }
    }
    match e {
        Expr::Call { args, .. } => args.iter_mut().for_each(|a| first_of(a, loose)),
        Expr::Agg { over: Some(o), .. } => o.on.iter_mut().for_each(|x| first_of(&mut x.1, loose)),
        Expr::Case { when, otherwise } => {
            when.iter_mut().for_each(|(p, e)| {
                pred(p, loose);
                first_of(e, loose)
            });
            first_of(otherwise, loose)
        }
        Expr::Map { of, otherwise, .. } => {
            first_of(of, loose);
            if let Some(o) = otherwise {
                first_of(o, loose)
            }
        }
        _ => {}
    }
}
/// Columns read outside a fold: a grouped report must group by them.
fn plain_cols(e: &Expr, out: &mut Vec<Expr>) {
    let pred = |p: &Pred, out: &mut Vec<Expr>| {
        fn walk(p: &Pred, out: &mut Vec<Expr>) {
            match p {
                Pred::True => {}
                Pred::All(v) | Pred::Any(v) => v.iter().for_each(|p| walk(p, out)),
                Pred::Not(p) => walk(p, out),
                Pred::Cmp { left, right, .. } => {
                    plain_cols(left, out);
                    plain_cols(right, out)
                }
                Pred::In { of, .. } | Pred::StartsWith { of, .. } | Pred::Contains { of, .. } => {
                    plain_cols(of, out)
                }
                Pred::Blank(e) => plain_cols(e, out),
                Pred::Exists(o, _) => o.on.iter().for_each(|x| plain_cols(&x.1, out)),
            }
        }
        walk(p, out)
    };
    match e {
        Expr::Col { .. } => {
            if !out.contains(e) {
                out.push(e.clone())
            }
        }
        Expr::Const(_) | Expr::ReportDate => {}
        Expr::Call { args, .. } => args.iter().for_each(|a| plain_cols(a, out)),
        Expr::Agg {
            over, filter, of, ..
        } => {
            if let Some(o) = over {
                o.on.iter().for_each(|x| plain_cols(&x.1, out));
                // a condition inside may look back at the line
                let mut inner = vec![];
                pred(filter, &mut inner);
                plain_cols(of, &mut inner);
                for e in inner {
                    let Expr::Col { alias, .. } = &e else {
                        continue;
                    };
                    let own = alias == "child" || o.joins.iter().any(|j| j.alias == *alias);
                    if !own && !out.contains(&e) {
                        out.push(e);
                    }
                }
            }
        }
        Expr::Case { when, otherwise } => {
            when.iter().for_each(|(p, e)| {
                pred(p, out);
                plain_cols(e, out)
            });
            plain_cols(otherwise, out)
        }
        Expr::Map { of, otherwise, .. } => {
            plain_cols(of, out);
            if let Some(o) = otherwise {
                plain_cols(o, out)
            }
        }
    }
}

fn wrong_cells(
    db: &Db,
    reg: &Reg,
    s: &Shape,
    rules: &[(usize, Expr, f64)],
    bar: f64,
    done: &Told,
    out: &mut Finding,
) {
    let lab = &s.lab;
    let cats = kids::cats(db, &lab.scope.frame, 0, 9.0);
    for (f, e, rate) in rules {
        let fl = &reg.f[*f];
        let x = lab.scope.eval(db, e);
        let g = lab.goal(*f);
        let same = lab.same(&g, &x);
        // a column with more slips than its neighbours: slips all the same when they lie anywhere
        let sure = *rate >= bar || *rate >= bar - 0.025 && scattered(&cats, &same);
        let mut known: Map<Key, usize> = Map::default();
        (0..same.len())
            .filter(|i| same[*i])
            .for_each(|i| *known.entry(g.keys[i]).or_default() += 1);
        for i in 0..same.len() {
            if same[i] {
                continue;
            }
            let r = lab.line[i];
            if done.records.contains(&r) {
                continue;
            }
            let above = if i > 0 && lab.line[i - 1] + 1 == r {
                Some(&x[i - 1])
            } else {
                None
            };
            let (kind, explain, confidence) =
                mistakes::judge(fl, &g.y[i], &x[i], above, known.contains_key(&g.keys[i]));
            use MistakeKind::*;
            let slip = matches!(kind, DigitsSwapped | DecimalPoint | Typo) && confidence >= 0.9;
            if !sure && !slip {
                continue;
            }
            let expected = if fl.is == Is::Number {
                number(&x[i]).map_or(x[i].clone(), |v| kids::whole(round(v, fl.dec)))
            } else {
                x[i].clone()
            };
            out.mistakes.push(Mistake {
                at: reg.at(*f, r).to_string(),
                heading: fl.heading.clone(),
                in_book: g.y[i].clone(),
                expected,
                kind,
                explain,
                confidence,
            });
        }
    }
}

/// A line whose key is written wrong stands on the wrong row, or on none, while its own row looks forgotten.
/// All its other cells tell where it belongs.
fn reseat(db: &Db, reg: &Reg, s: &mut Shape, rules: &[(usize, Expr, f64)]) {
    if s.group || s.daily || s.missing_row.is_empty() || s.missing_row.len() != s.missing.len() {
        return;
    }
    let old = &s.lab.scope.frame;
    if s.missing_row.len() > 3000 || old.nodes.iter().skip(1).any(|n| n.link.is_none()) {
        return;
    }
    let days = s.missing.iter().map(|m| Some(m.1)).collect();
    let mut frame = Frame::new("row", old.nodes[0].table, s.missing_row.clone(), days);
    for n in &old.nodes[1..] {
        frame.follow(db, n.parent, n.link.as_ref().unwrap());
    }
    if frame.nodes.len() != old.nodes.len()
        || frame
            .nodes
            .iter()
            .zip(&old.nodes)
            .any(|(a, b)| a.alias != b.alias)
    {
        return;
    }
    let new = Scope { frame, group: None };
    let mut there: Vec<(usize, Vec<Value>)> = vec![];
    // bits a record gets right where it stands, and how many cells it gets wrong
    let mut now: Vec<(f32, usize)> = vec![(0.0, 0); reg.n()];
    for (f, e, _) in rules {
        let g = s.lab.goal(*f);
        let same = s.lab.same(&g, &s.lab.scope.eval(db, e));
        for (l, r) in s.lab.line.iter().enumerate() {
            if same[l] {
                now[*r].0 += reg.f[*f].bits[*r];
            } else {
                now[*r].1 += 1;
            }
        }
        there.push((*f, new.eval(db, e)));
    }
    let strange: std::collections::HashSet<usize> = s.strange.iter().copied().collect();
    let mut moves: Vec<(f32, usize, usize)> = vec![];
    for r in (0..reg.n()).filter(|r| strange.contains(r) || now[*r].1 >= 2) {
        for m in 0..s.missing_row.len() {
            let (mut bits, mut hit, mut n) = (0.0, 0, 0);
            for (f, x) in &there {
                let y = &reg.f[*f].y[r];
                if y.is_blank() {
                    continue;
                }
                n += 1;
                if agree(y, &x[m], reg.f[*f].dec) {
                    hit += 1;
                    bits += reg.f[*f].bits[r];
                }
            }
            let own = if strange.contains(&r) { 7.0 } else { now[r].0 };
            if hit >= 3 && hit * 2 >= n && bits > own + 8.0 {
                moves.push((bits - own, r, m));
            }
        }
    }
    moves.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mut from, mut to): (Set<u32>, Set<u32>) = Default::default();
    let lab = &mut s.lab;
    for (_, r, m) in moves {
        if from.contains(&(r as u32)) || to.contains(&(m as u32)) {
            continue;
        }
        from.insert(r as u32);
        to.insert(m as u32);
        let l = match lab.line.iter().position(|x| *x == r) {
            Some(l) => l,
            None => {
                lab.line.push(r);
                lab.held.push(reg.held[r]);
                lab.scope.frame.day.push(reg.d[r]);
                lab.scope.frame.rows.iter_mut().for_each(|x| x.push(NONE));
                lab.scope.frame.n += 1;
                lab.line.len() - 1
            }
        };
        for (a, b) in lab.scope.frame.rows.iter_mut().zip(&new.frame.rows) {
            a[l] = b[m];
        }
    }
    if from.is_empty() {
        return;
    }
    let mut order: Vec<usize> = (0..lab.line.len()).collect();
    order.sort_by_key(|l| lab.line[*l]);
    lab.scope.frame = lab.scope.frame.pick(&order);
    lab.held = order.iter().map(|l| lab.held[*l]).collect();
    lab.line = order.iter().map(|l| lab.line[*l]).collect();
    s.found += from
        .iter()
        .filter(|r| strange.contains(&(**r as usize)))
        .count();
    s.extra = s.extra.saturating_sub(to.len());
    s.strange.retain(|r| !from.contains(&(*r as u32)));
    let mut i = 0;
    s.missing.retain(|_| {
        i += 1;
        !to.contains(&(i - 1))
    });
    let mut i = 0;
    s.missing_row.retain(|_| {
        i += 1;
        !to.contains(&(i - 1))
    });
}

/// Whether the lines a rule is wrong on lie together under one word: then something is missing in the rule.
/// Slips of people lie anywhere.
fn scattered(cats: &[kids::Cat], same: &[bool]) -> bool {
    let wrong = same.iter().filter(|x| !**x).count() as f64;
    let n = same.len() as f64;
    if wrong < 4.0 {
        return true;
    }
    cats.iter().all(|c| {
        let mut all = vec![0.0; c.values.len()];
        let mut bad = vec![0.0; c.values.len()];
        for (i, id) in c.ids.iter().enumerate() {
            all[*id as usize] += 1.0;
            bad[*id as usize] += !same[i] as usize as f64;
        }
        (0..all.len()).all(|v| {
            let due = wrong * all[v] / n;
            bad[v] < 4.0 || bad[v] < due * 2.5 + 3.0 && !(bad[v] >= wrong * 0.9 && all[v] < n * 0.8)
        })
    })
}

/// Lines whose mistake is told already, and rows that are not missing but written under another name.
#[derive(Default)]
struct Told {
    records: std::collections::HashSet<usize>,
    missing: std::collections::HashSet<usize>,
}

/// When most figures of a line are off at once, the figures are right and the line's date or name is wrong.
fn wrong_lines(
    db: &Db,
    reg: &Reg,
    s: &Shape,
    rules: &[(usize, Expr, f64)],
    out: &mut Finding,
) -> Told {
    let mut told = Told::default();
    let Some(day) = reg.day.filter(|_| s.sure && s.daily) else {
        return told;
    };
    let lab = &s.lab;
    // figures that say something about the line: not its date, not its name
    let mut off: Map<u64, (usize, usize)> = Map::default();
    for (f, e, _) in rules.iter().filter(|r| reg.f[r.0].is == Is::Number) {
        let x = lab.scope.eval(db, e);
        let same = lab.same(&lab.goal(*f), &x);
        for (l, r) in lab.line.iter().enumerate() {
            let o = off.entry(*r as u64).or_default();
            o.0 += !same[l] as usize;
            o.1 += 1;
        }
    }
    let odd = |r: usize| {
        off.get(&(r as u64))
            .is_some_and(|o| o.0 >= 2 && o.0 * 2 >= o.1)
    };
    let strange: std::collections::HashSet<usize> = s.strange.iter().copied().collect();
    let keys: Vec<usize> = (0..reg.f.len())
        .filter(|f| *f != day && s.missing.iter().any(|m| !m.0[*f].is_blank()))
        .collect();
    let key_of = |r: usize| -> Vec<Key> { keys.iter().map(|f| reg.f[*f].keys[r]).collect() };
    let missing: Vec<(Vec<Key>, chrono::NaiveDate)> = s
        .missing
        .iter()
        .map(|(v, d)| (keys.iter().map(|f| key(&v[*f])).collect(), *d))
        .collect();
    let mut say = |f: usize, r: usize, x: Value, why: String, kind: MistakeKind| {
        out.mistakes.push(Mistake {
            at: reg.at(f, r).to_string(),
            heading: reg.f[f].heading.clone(),
            in_book: reg.f[f].y[r].clone(),
            expected: x,
            kind,
            explain: why,
            confidence: 0.85,
        });
    };
    // the date: its neighbours on the sheet share another one
    if !reg.f[day].derived {
        for r in 1..reg.n().saturating_sub(1) {
            let (Some(a), Some(b)) = (reg.d[r - 1], reg.d[r + 1]) else {
                continue;
            };
            let near = reg.sheet(r - 1) == reg.sheet(r) && reg.sheet(r) == reg.sheet(r + 1);
            if !near {
                continue;
            }
            let k = key_of(r);
            // the line the database has on the neighbours' day
            let open = |d: chrono::NaiveDate| {
                (0..missing.len()).find(|m| missing[*m].1 == d && missing[*m].0 == k)
            };
            let bad = strange.contains(&r) || odd(r);
            let other = |d: chrono::NaiveDate| reg.d[r] != Some(d);
            let a = match (open(a), open(b)) {
                _ if a == b && other(a) && (bad || open(a).is_some()) => a,
                (Some(_), None) if other(a) && bad => a,
                (None, Some(_)) if other(b) && bad => b,
                _ => continue,
            };
            told.records.insert(r);
            told.missing.extend(open(a));
            say(
                day,
                r,
                Value::Date(a),
                format!(
                    "The rows next to it are of {}, and the figures of this row belong to that day too.",
                    a.format("%d/%m/%Y")
                ),
                MistakeKind::WrongDay,
            );
        }
    }
    // the name: the database has a line that day which nobody wrote, and this one it does not have
    if let [f] = keys[..] {
        let own = reg.f[f].of.unwrap_or(f);
        let mut twice: Map<Key, Vec<usize>> = Map::default();
        for r in 0..reg.n() {
            if let Some(d) = reg.d[r] {
                twice
                    .entry(mix(date_key(d), reg.f[f].keys[r]))
                    .or_default()
                    .push(r);
            }
        }
        for r in 0..reg.n() {
            let Some(d) = reg.d[r].filter(|_| !told.records.contains(&r)) else {
                continue;
            };
            let double = twice
                .get(&mix(date_key(d), reg.f[f].keys[r]))
                .is_some_and(|t| t.len() > 1);
            if !(strange.contains(&r) || double && odd(r)) {
                continue;
            }
            // how the workbook writes the lines that are missing that day
            let open: Vec<(usize, Value)> = (0..missing.len())
                .filter(|m| missing[*m].1 == d && !told.missing.contains(m))
                .filter_map(|m| {
                    let i = (0..reg.n()).find(|i| reg.f[f].keys[*i] == missing[m].0[0])?;
                    Some((m, reg.f[own].y[i].clone()))
                })
                .collect();
            let y = &reg.f[own].y[r];
            let above = (r > 0).then(|| &reg.f[own].y[r - 1]);
            let judged: Vec<_> = open
                .iter()
                .map(|(_, x)| mistakes::judge(&reg.f[own], y, x, above, double))
                .collect();
            use MistakeKind::*;
            let slips: Vec<usize> = (0..open.len())
                .filter(|i| matches!(judged[*i].0, Typo | DigitsSwapped))
                .collect();
            let i = match (&slips[..], open.len()) {
                ([i], _) => *i,
                (_, 1) => 0,
                _ => continue,
            };
            told.missing.insert(open[i].0);
            told.records.insert(r);
            let (kind, why, _) = judged[i].clone();
            say(own, r, open[i].1.clone(), why, kind);
        }
    }
    told
}

fn wrong_rows(reg: &Reg, s: &Shape, done: &Told, out: &mut Finding) {
    if !s.sure {
        return;
    }
    let first = |r: usize| {
        (0..reg.f.len())
            .map(|f| reg.at(f, r))
            .find(|a| !a.is_empty())
            .unwrap_or("")
            .to_string()
    };
    let head = reg
        .f
        .iter()
        .find(|f| !f.derived)
        .map_or(String::new(), |f| f.heading.clone());
    if !s.group {
        let mut seen: std::collections::HashMap<(u32, Option<chrono::NaiveDate>), usize> =
            Default::default();
        for (l, r) in s.lab.line.iter().enumerate() {
            let k = (
                s.lab.scope.frame.rows[0][l],
                if s.daily { reg.d[*r] } else { None },
            );
            if let Some(p) = seen.get(&k) {
                out.mistakes.push(Mistake {
                    at: first(*r),
                    heading: head.clone(),
                    in_book: Value::Null,
                    expected: Value::Null,
                    kind: MistakeKind::DoubleRow,
                    explain: format!("The same row is already at {}.", first(*p)),
                    confidence: 0.9,
                });
            } else {
                seen.insert(k, *r);
            }
        }
        for r in &s.strange {
            if s.daily {
                break;
            }
            out.mistakes.push(Mistake {
                at: first(*r),
                heading: head.clone(),
                in_book: Value::Null,
                expected: Value::Null,
                kind: MistakeKind::ExtraRow,
                explain: "The database has no such row for this report.".into(),
                confidence: 0.7,
            });
        }
    }
    // name a missing row by the field that tells rows apart best
    let mut by: Vec<usize> = (0..reg.f.len())
        .filter(|f| !reg.f[*f].derived && !reg.f[*f].helper && Some(*f) != reg.day)
        .collect();
    by.sort_by_key(|f| {
        std::cmp::Reverse((
            reg.f[*f].distinct * 100 / reg.f[*f].filled.max(1),
            reg.f[*f].is == Is::Text,
        ))
    });
    for (_, (v, d)) in s
        .missing
        .iter()
        .enumerate()
        .filter(|m| !done.missing.contains(&m.0))
    {
        let Some(f) = by.iter().find(|f| !v[**f].is_blank()) else {
            continue;
        };
        let sheet = (0..reg.n())
            .filter(|r| reg.d[*r].is_some_and(|x| x <= *d))
            .max_by_key(|r| reg.d[*r])
            .map_or("", |r| reg.sheet(r));
        out.mistakes.push(Mistake {
            at: sheet.to_string(),
            heading: reg.f[*f].heading.clone(),
            in_book: Value::Null,
            expected: v[*f].clone(),
            kind: MistakeKind::MissingRow,
            explain: format!(
                "{} of {} is in the database but not in the workbook.",
                show(&v[*f]),
                d.format("%d/%m/%Y")
            ),
            confidence: 0.8,
        });
    }
}

struct Clock {
    on: bool,
    #[cfg(not(target_arch = "wasm32"))]
    t: std::cell::Cell<std::time::Instant>,
}
impl Clock {
    fn new(on: bool) -> Clock {
        Clock {
            on,
            #[cfg(not(target_arch = "wasm32"))]
            t: std::cell::Cell::new(std::time::Instant::now()),
        }
    }
    fn lap(&self, _what: &str) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.on {
            let held = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
            let of = |k: &str| {
                let l = held.lines().find(|l| l.starts_with(k)).unwrap_or("");
                l.split_whitespace()
                    .nth(1)
                    .and_then(|x| x.parse::<usize>().ok())
                    .unwrap_or(0)
                    / 1000
            };
            eprintln!(
                "    [{:>5} ms] {_what}, {} MB of at most {}",
                self.t
                    .replace(std::time::Instant::now())
                    .elapsed()
                    .as_millis(),
                of("VmRSS"),
                of("VmHWM")
            );
        }
        #[cfg(target_arch = "wasm32")]
        let _ = self.on;
    }
}
