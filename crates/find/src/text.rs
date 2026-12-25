//! Text taken out of other text, and text put together from pieces.
use crate::cell::*;
use crate::lab::*;
use crate::scope::*;
use model::*;

/// Text (or anything that can be written) known for every line.
pub struct Word {
    pub expr: Expr,
    pub cost: f32,
    pub v: Vec<Value>,
}
const SEPS: [&str; 9] = ["-", "/", " ", "_", ".", ",", "(", ":", "#"];

fn up(v: &Value) -> Vec<char> {
    show(v).to_uppercase().chars().collect()
}
fn konst(n: usize) -> Expr {
    Expr::Const(Value::Int(n as i64))
}

/// `y` as a part of one text: its beginning, end, middle, or one side of a separator.
pub fn part_of(g: &Goal, words: &[Word], need: f64) -> Vec<(Expr, f32)> {
    let y: Vec<(usize, Vec<char>)> = g
        .probe
        .iter()
        .map(|i| (*i, up(&g.y[*i])))
        .filter(|x| !x.1.is_empty())
        .collect();
    if y.len() < 3 {
        return vec![];
    }
    let n = y.len();
    let enough = |f: &dyn Fn(usize, &[char]) -> bool| {
        let miss_max = n - (n as f64 * need).ceil() as usize;
        let mut miss = 0;
        for (i, t) in &y {
            if !f(*i, t) {
                miss += 1;
                if miss > miss_max {
                    return false;
                }
            }
        }
        true
    };
    let mut out = vec![];
    for w in words {
        let x: Map<usize, Vec<char>> = y.iter().map(|(i, _)| (*i, up(&w.v[*i]))).collect();
        // y must at least occur in it
        if !enough(&|i, t| x[&i].len() > t.len() && x[&i].windows(t.len()).any(|p| p == t)) {
            continue;
        }
        let same = |e: Expr, c: f32, out: &mut Vec<(Expr, f32)>| out.push((e, w.cost + c));
        let mut lens: Vec<usize> = y.iter().map(|x| x.1.len()).collect();
        lens.sort();
        let len = lens[lens.len() / 2];
        let trim = |s: &[char]| s.iter().collect::<String>().trim().to_string();
        let is = |a: &[char], t: &[char]| trim(a) == t.iter().collect::<String>();
        if enough(&|i, t| is(&x[&i][..len.min(x[&i].len())], t)) {
            same(
                call(Func::Left, vec![w.expr.clone(), konst(len)]),
                4.0,
                &mut out,
            );
        }
        if enough(&|i, t| is(&x[&i][x[&i].len().saturating_sub(len)..], t)) {
            same(
                call(Func::Right, vec![w.expr.clone(), konst(len)]),
                4.0,
                &mut out,
            );
        }
        for at in 1..24usize {
            if enough(&|i, t| x[&i].len() > at && is(&x[&i][at..(at + len).min(x[&i].len())], t)) {
                same(
                    call(Func::Mid, vec![w.expr.clone(), konst(at + 1), konst(len)]),
                    7.0,
                    &mut out,
                );
                break;
            }
        }
        for s in SEPS {
            let sep: Vec<char> = s.chars().collect();
            let cut = |i: usize| x[&i].windows(1).position(|p| p == &sep[..]);
            let e = |f| call(f, vec![w.expr.clone(), Expr::Const(Value::text(s))]);
            if enough(&|i, t| {
                cut(i).is_some_and(|c| is(&x[&i][..c], t)) || cut(i).is_none() && x[&i] == t
            }) && y.iter().any(|y| cut(y.0).is_some())
            {
                same(e(Func::Before), 4.0, &mut out);
            }
            if enough(&|i, t| cut(i).is_some_and(|c| is(&x[&i][c + 1..], t))) {
                same(e(Func::After), 4.0, &mut out);
            }
            // between two separators
            for s2 in SEPS {
                let sep2 = s2.chars().next().unwrap();
                if enough(&|i, t| {
                    cut(i).is_some_and(|c| {
                        let rest = &x[&i][c + 1..];
                        rest.iter()
                            .position(|q| *q == sep2)
                            .is_some_and(|d| is(&rest[..d], t))
                    })
                }) {
                    same(
                        call(
                            Func::Before,
                            vec![e(Func::After), Expr::Const(Value::text(s2))],
                        ),
                        7.0,
                        &mut out,
                    );
                }
            }
        }
    }
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out.truncate(8);
    out
}

/// `y` as pieces one after another: columns, numbers padded with zeros, fixed text between them.
pub fn assemble(g: &Goal, lines: &[usize], words: &[&Word]) -> Option<(Expr, f32)> {
    let mut y: Vec<(usize, Vec<char>)> = lines
        .iter()
        .map(|i| (*i, up(&g.y[*i])))
        .filter(|x| !x.1.is_empty())
        .collect();
    y.truncate(24);
    if y.len() < 4 {
        return None;
    }
    let n = y.len();
    // each word in the ways it may be written; only those that occur in most of the texts
    struct Form {
        expr: Expr,
        cost: f32,
        s: Vec<Vec<char>>,
    }
    let mut forms: Vec<Form> = vec![];
    for w in words {
        let mut ways: Vec<(Expr, f32, Vec<Vec<char>>)> = vec![];
        let v: Vec<Value> = y.iter().map(|(i, _)| w.v[*i].clone()).collect();
        if v.iter().filter(|v| !v.is_blank()).count() * 10 < n * 8 {
            continue;
        }
        let f = |e: Expr, c: f32, via: &dyn Fn(&Value) -> Value| {
            (
                e,
                w.cost + c,
                v.iter().map(|x| up(&via(x))).collect::<Vec<_>>(),
            )
        };
        if v.iter().any(|v| v.as_date().is_some()) {
            if v.iter()
                .any(|v| matches!(v, Value::DateTime(t) if t.time() != chrono::NaiveTime::MIN))
            {
                for (k, form) in model::TIME_FORMS.iter().enumerate() {
                    let form = Value::text(form);
                    ways.push(f(
                        call(
                            Func::TimeText,
                            vec![w.expr.clone(), Expr::Const(form.clone())],
                        ),
                        1.0 + k as f32 * 0.1,
                        &|x| apply(Func::TimeText, &[x.clone(), form.clone()]),
                    ));
                }
            }
            for (func, c) in [
                (Func::Day, 3.0),
                (Func::Month, 3.0),
                (Func::Year, 3.0),
                (Func::MonthName, 3.0),
            ] {
                let e = call(func, vec![w.expr.clone()]);
                ways.push(f(e.clone(), c, &|x| apply(func, &[x.clone()])));
                if matches!(func, Func::Day | Func::Month) {
                    let pad = |x: &Value| {
                        apply(
                            Func::PadLeft,
                            &[apply(func, &[x.clone()]), Value::Int(2), Value::text("0")],
                        )
                    };
                    ways.push(f(
                        call(
                            Func::PadLeft,
                            vec![e.clone(), konst(2), Expr::Const(Value::text("0"))],
                        ),
                        c + 1.0,
                        &pad,
                    ));
                }
                if func == Func::Year {
                    ways.push(f(call(Func::Right, vec![e, konst(2)]), c + 1.0, &|x| {
                        apply(Func::Right, &[apply(func, &[x.clone()]), Value::Int(2)])
                    }));
                }
            }
        } else {
            ways.push(f(w.expr.clone(), 0.0, &|x| x.clone()));
            // a long key with zeros in front, written as the number it is
            if v.iter()
                .any(|v| matches!(v, Value::Text(t) if t.starts_with('0')))
                && v.iter().all(|v| v.is_blank() || number(v).is_some())
            {
                let e = call(Func::ToNumber, vec![w.expr.clone()]);
                ways.push(f(call(Func::ToText, vec![e]), 1.0, &|x| {
                    apply(Func::ToNumber, &[x.clone()])
                }));
            }
            for k in 1..=4 {
                ways.push(f(
                    call(Func::Left, vec![w.expr.clone(), konst(k)]),
                    3.0,
                    &|x| apply(Func::Left, &[x.clone(), Value::Int(k as i64)]),
                ));
            }
            if v.iter()
                .all(|v| v.is_blank() || number(v).is_some_and(|x| x.fract() == 0.0 && x >= 0.0))
            {
                let most = y.iter().map(|y| y.1.len()).max().unwrap_or(0).min(12);
                for k in 2..=most {
                    ways.push(f(
                        call(
                            Func::PadLeft,
                            vec![w.expr.clone(), konst(k), Expr::Const(Value::text("0"))],
                        ),
                        2.0,
                        &|x| {
                            if x.is_blank() {
                                Value::Null
                            } else {
                                apply(
                                    Func::PadLeft,
                                    &[x.clone(), Value::Int(k as i64), Value::text("0")],
                                )
                            }
                        },
                    ));
                }
            }
        }
        for (expr, cost, s) in ways {
            let inside = s
                .iter()
                .zip(&y)
                .filter(|(a, (_, b))| !a.is_empty() && b.windows(a.len()).any(|p| p == &a[..]))
                .count();
            let varied = s.iter().any(|x| x != &s[0]);
            if inside * 10 >= n * 8 && varied && !forms.iter().any(|f| f.s == s) {
                forms.push(Form { expr, cost, s });
            }
        }
    }
    forms.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    forms.truncate(40);
    if forms.is_empty() {
        return None;
    }
    // walk through all texts at once; a text left behind (a typing mistake) is allowed for one in six
    #[derive(Clone)]
    struct Walk {
        at: Vec<Option<usize>>,
        parts: Vec<Result<usize, String>>,
        cost: f32,
    }
    let lost = n / 6;
    let mut open = vec![Walk {
        at: vec![Some(0); n],
        parts: vec![],
        cost: 0.0,
    }];
    let mut done: Option<Walk> = None;
    for _ in 0..9 {
        let mut next: Vec<Walk> = vec![];
        for w in &open {
            if w.at
                .iter()
                .zip(&y)
                .filter(|(a, (_, t))| a.is_none_or(|a| a != t.len()))
                .count()
                <= lost
            {
                if done.as_ref().is_none_or(|d| w.cost < d.cost) {
                    done = Some(w.clone());
                }
                continue;
            }
            for (fi, f) in forms.iter().enumerate() {
                let at: Vec<Option<usize>> =
                    w.at.iter()
                        .zip(&f.s)
                        .zip(&y)
                        .map(|((a, s), (_, t))| {
                            a.filter(|a| t[*a..].starts_with(s) && (!s.is_empty()))
                                .map(|a| a + s.len())
                        })
                        .collect();
                if at.iter().filter(|a| a.is_none()).count() <= lost {
                    let mut parts = w.parts.clone();
                    parts.push(Ok(fi));
                    next.push(Walk {
                        at,
                        parts,
                        cost: w.cost + f.cost + 1.0,
                    });
                }
            }
            // the longest fixed text most share here, and every shorter one
            if !matches!(w.parts.last(), Some(Err(_))) {
                let mut lit: Vec<char> = vec![];
                while lit.len() < 12 {
                    let mut c: Map<u32, usize> = Map::default();
                    w.at.iter().zip(&y).for_each(|(a, (_, t))| {
                        if let Some(a) = a {
                            if t[*a..].starts_with(&lit) && t.len() > a + lit.len() {
                                *c.entry(t[a + lit.len()] as u32).or_default() += 1;
                            }
                        }
                    });
                    let Some((ch, k)) = c.into_iter().max_by_key(|x| x.1) else {
                        break;
                    };
                    if n - k > lost {
                        break;
                    }
                    lit.push(char::from_u32(ch).unwrap());
                    let at: Vec<Option<usize>> =
                        w.at.iter()
                            .zip(&y)
                            .map(|(a, (_, t))| {
                                a.filter(|a| t[*a..].starts_with(&lit))
                                    .map(|a| a + lit.len())
                            })
                            .collect();
                    let mut parts = w.parts.clone();
                    parts.push(Err(lit.iter().collect()));
                    next.push(Walk {
                        at,
                        parts,
                        cost: w.cost + 2.0 + lit.len() as f32,
                    });
                }
            }
        }
        next.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        next.truncate(120);
        if next.is_empty() {
            break;
        }
        open = next;
    }
    let d = done?;
    if !d.parts.iter().any(|p| p.is_ok()) {
        return None;
    }
    let args: Vec<Expr> = d
        .parts
        .iter()
        .map(|p| match p {
            Ok(i) => forms[*i].expr.clone(),
            Err(s) => Expr::Const(Value::text(s)),
        })
        .collect();
    let e = if args.len() == 1 {
        args.into_iter().next().unwrap()
    } else {
        call(Func::Concat, args)
    };
    Some((e, d.cost))
}
