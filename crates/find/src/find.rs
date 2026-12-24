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
}
pub type Progress<'p> = &'p (dyn Fn(&str, f32) + Sync);

pub fn find(db: &Database, regions: &[Region], opts: &Opts, progress: Progress) -> Vec<Finding> {
    find_in(&Store::of(db), regions, opts, progress)
}
/// The same for tables that were packed one by one: a large copy never has to be in memory as a whole.
pub fn find_in(db: &Store, regions: &[Region], opts: &Opts, progress: Progress) -> Vec<Finding> {
    say!(opts, "tables packed in {} MB", db.bytes() >> 20);
    let db = Db::new(db);
    regions
        .iter()
        .enumerate()
        .map(|(i, r)| {
            progress(&r.id, i as f32 / regions.len() as f32);
            let f = region(&db, r, opts);
            db.tidy();
            f
        })
        .collect()
}

struct Answer<'a, 'd> {
    shape: Shape<'a, 'd>,
    /// Best rule per field, worked out on the shape's lines.
    best: Vec<Option<Cand>>,
    total: f32,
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
                    Source::Typed {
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
    let given = names::given(db, &mut reg, &hits);
    if let Some((f, n)) = &given {
        say!(opts, "  names {} {:?}", reg.f[*f].heading, n);
        hits = anchor::hits(db, &reg);
    }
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
    let anchors: Vec<Anchor> = par(cand.len(), |i| anchor(db, &reg, &hits, cand[i]))
        .into_iter()
        .flatten()
        .collect();
    clock.lap("anchors");
    let n = reg.n() as f32;
    let mut order: Vec<(f32, usize)> = anchors
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let one = a.ties.iter().filter(|t| **t == 1).count() as f32 / n;
            let mut pair: Vec<(u32, Option<chrono::NaiveDate>)> = (0..reg.n())
                .filter(|r| a.ties[*r] == 1)
                .map(|r| (a.row[r], reg.d[r]))
                .collect();
            let have = pair.len().max(1);
            pair.sort();
            pair.dedup();
            let own = pair.len() as f32 / have as f32;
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
    let open: Vec<usize> = (0..reg.f.len())
        .filter(|f| reg.f[*f].known.is_none() && !reg.f[*f].derived && special(&reg, *f).is_none())
        .filter(|f| {
            // one column alone, while tuning
            let only = std::env::var("FIND_ONLY").ok().filter(|_| opts.verbose);
            only.is_none_or(|o| o.split(',').any(|o| reg.f[*f].heading.contains(o)))
        })
        .collect();
    let mut answers: Vec<Answer> = vec![];
    let top = order.first().map_or(0.0, |x| x.0);
    let mut shapes: Vec<(f64, Shape)> = vec![];
    for (q, i) in order
        .iter()
        .filter(|x| x.0 > 0.0 && x.0 >= top * 0.35)
        .take(6)
    {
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
            shapes.push((*q as f64 * (0.1 + 0.9 * f1.powi(3)), s));
        }
        clock.lap("shape");
    }
    shapes.sort_by(|a, b| b.0.total_cmp(&a.0));
    if let Some((_, s)) = shapes.into_iter().next() {
        answers.push(solve_all(db, &reg, s, &open, &hits, opts));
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
        let mut tried: Vec<(f64, usize, Pred)> = par(plans.len(), |i| {
            rows::group_filter(db, &reg, &plans[i], &numbers)
                .map(|(p, v)| (v + plans[i].quality * 0.5, i, p))
        })
        .into_iter()
        .flatten()
        .collect();
        tried.sort_by(|a, b| b.0.total_cmp(&a.0));
        clock.lap("group filters");
        for (v, i, p) in tried.iter().take(4) {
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
        if let Some((_, i, p)) = tried.first() {
            if let Some(s) = rows::grouped(db, &reg, &plans[*i], p, 1200) {
                say!(opts, "  group found {} extra {}", s.found, s.extra);
                answers.push(solve_all(db, &reg, s, &open, &hits, opts));
                clock.lap("group columns");
            }
        }
    }
    let best = answers
        .into_iter()
        .max_by(|a, b| a.total.total_cmp(&b.total));
    let mut out = finish(db, &reg, best, out, opts);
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
    // tables that can be reached by the report date alone
    let mut dates = vec![];
    if shape.daily {
        if let Some(df) = reg.day {
            for (t, h) in hits.iter().enumerate() {
                for (f, c, s) in h {
                    if *f == df
                        && *s > 0.8
                        && shape.group
                        && shape.rule.group_by.len() == 1
                        && rows::record_key(reg, &[]).is_some()
                    {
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
    let mut b = Bench::new(
        lab,
        shape.daily && !(shape.group && shape.rule.group_by.len() == 1),
        &dates,
    );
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
        for &f in open {
            let done = best[f].as_ref().is_some_and(settled);
            let below = |c: &Cand| {
                let n = (c.fit.n + c.fit.held_n) as f64;
                c.fit.all() < level - 0.008 && (level - c.fit.all()) * n >= 3.0
            };
            if done && !(pass == 2 && best[f].as_ref().is_some_and(below)) || !done && pass == 2 {
                continue;
            }
            let mut c = None;
            if pass > 0 && reg.f[f].is == Is::Number {
                let s = sums.get_or_insert_with(|| kids::running(db, &b.small.scope, &shape.rule));
                let mut w = Watch::new(b.timed);
                c = b.solve_running(f, s);
                w.lap("running");
            }
            if !c.as_ref().is_some_and(settled) || pass == 2 {
                if let Some(d) = b.solve(f, all.clone(), pass) {
                    better(&mut c, d);
                }
            }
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
    Answer { shape, best, total }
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
                    .filter(|i| *i != f && reg.f[*i].distinct > 1)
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

fn finish(db: &Db, reg: &Reg, best: Option<Answer>, mut out: Finding, opts: &Opts) -> Finding {
    let n = reg.n();
    let Some(mut a) = best else {
        for (i, f) in reg.f.iter().enumerate() {
            let s = f
                .known
                .clone()
                .or_else(|| special(reg, i))
                .unwrap_or(Source::Typed {
                    why: "No table of the database holds these rows.".into(),
                });
            out.fields.push(plain_finding(
                f,
                s,
                if f.known.is_some() { 0.99 } else { 0.6 },
            ));
        }
        out.score.rows = n;
        return out;
    };
    // which rows a report has comes first: figures beside the wrong rows prove nothing
    let f1 = 2.0 * a.shape.found as f64 / (a.shape.found + a.shape.extra + n) as f64;
    // rows picked by hand from a table that has them all are known too, though no rule picks them
    let one_each = !a.shape.daily && !a.shape.group && a.shape.found * 100 >= n * 95;
    let rows_known = a.shape.sure || f1 >= 0.8 || one_each;
    let mut rules: Vec<Expr> = vec![];
    let mut shown: Vec<(usize, Expr, f64)> = vec![];
    if let Some(d) = reg.day.filter(|_| a.shape.group || a.shape.daily) {
        // the lines were found by it
        if let Some(c) = &mut a.best[d] {
            c.expr = Expr::ReportDate;
        }
    }
    for (i, f) in reg.f.iter().enumerate() {
        if let Some(s) = f.known.clone().or_else(|| special(reg, i)) {
            out.fields.push(plain_finding(f, s, 0.98));
            continue;
        }
        if f.derived {
            let day = Some(i) == reg.day;
            let mut ff = plain_finding(f, Source::Rule(Expr::ReportDate), 0.98);
            ff.explain = "The report date.".into();
            if !day {
                // an entity across the top, or the month of the sheet
                match a.best[i].clone() {
                    Some(c) => ff.source = Source::Rule(c.expr),
                    None => {
                        ff.source = Source::Unsure {
                            best: None,
                            why: "Taken from the layout of the sheet.".into(),
                        };
                        ff.confidence = 0.0;
                        ff.explain = "Taken from the layout of the sheet.".into();
                    }
                }
            }
            out.fields.push(ff);
            continue;
        }
        let Some(c) = a.best[i].take() else {
            let why = if f.is == Is::Number {
                "No column, total or calculation in the database gives these numbers."
            } else {
                "Nothing in the database gives these values."
            };
            out.fields
                .push(plain_finding(f, Source::Typed { why: why.into() }, 0.8));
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
        let (source, confidence, text) = if !rows_known && all >= 0.5 && k > 0.35 {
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
            (
                Source::Unsure { best: Some(c.expr.clone()), why: format!("The nearest thing in the database, {words}, is right on only {:.0}% of the rows.", all * 100.0) },
                all * 0.5,
                format!("Not certain. The nearest thing in the database, {words}, is right on only {:.0}% of the rows.", all * 100.0),
            )
        } else {
            let why = "Typed by people: nothing in the database gives these values.".to_string();
            (Source::Typed { why: why.clone() }, 0.8, why)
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
        if matches!(source, Source::Rule(_)) && all >= 0.93 && k >= 0.85 {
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
    wrong_cells(db, reg, &a.shape, &shown, level - 0.012, &mut out);
    wrong_rows(reg, &a.shape, &mut out);
    out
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
        Expr::Agg { over, .. } => {
            if let Some(o) = over {
                o.on.iter().for_each(|x| plain_cols(&x.1, out))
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
    out: &mut Finding,
) {
    let lab = &s.lab;
    for (f, e, rate) in rules {
        let fl = &reg.f[*f];
        let x = lab.scope.eval(db, e);
        let g = lab.goal(*f);
        let same = lab.same(&g, &x);
        let mut known: Map<Key, usize> = Map::default();
        (0..same.len())
            .filter(|i| same[*i])
            .for_each(|i| *known.entry(g.keys[i]).or_default() += 1);
        for i in 0..same.len() {
            if same[i] {
                continue;
            }
            let r = lab.line[i];
            let above = if i > 0 && lab.line[i - 1] + 1 == r {
                Some(&x[i - 1])
            } else {
                None
            };
            let (kind, explain, confidence) =
                mistakes::judge(fl, &g.y[i], &x[i], above, known.contains_key(&g.keys[i]));
            use MistakeKind::*;
            let slip = matches!(kind, DigitsSwapped | DecimalPoint | Typo) && confidence >= 0.9;
            if *rate < bar && !slip {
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

fn wrong_rows(reg: &Reg, s: &Shape, out: &mut Finding) {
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
        .filter(|f| !reg.f[*f].derived && Some(*f) != reg.day)
        .collect();
    by.sort_by_key(|f| {
        std::cmp::Reverse((
            reg.f[*f].distinct * 100 / reg.f[*f].filled.max(1),
            reg.f[*f].is == Is::Text,
        ))
    });
    for (v, d) in &s.missing {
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
            eprintln!(
                "    [{:>5} ms] {_what}",
                self.t
                    .replace(std::time::Instant::now())
                    .elapsed()
                    .as_millis()
            );
        }
        #[cfg(target_arch = "wasm32")]
        let _ = self.on;
    }
}
