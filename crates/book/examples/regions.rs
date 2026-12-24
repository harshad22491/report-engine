//! `regions [--json] books...`: what the reader finds, for people who test it.
fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let json = args.first().is_some_and(|a| a == "--json");
    if json {
        args.remove(0);
    }
    let books: Vec<book::Book> = args
        .iter()
        .map(|p| book::read(p, &std::fs::read(p).unwrap_or_default()))
        .collect();
    let all = book::regions(&books);
    if json {
        println!("{}", serde_json::to_string(&all).unwrap_or_default());
        return;
    }
    for b in books.iter().filter(|b| b.problem.is_some()) {
        println!("{}: {:?}", b.name, b.problem);
    }
    for r in &all {
        println!("\n== {} [{:?}] {} records", r.id, r.layout, r.rows.len());
        for (i, f) in r.fields.iter().enumerate() {
            let show = |k: Option<&model::Record>| {
                k.map_or(String::new(), |k| format!("{:?}", k.cells[i].value))
            };
            println!(
                "  {:4}{} {:32} dec {:?}{} {} | {} | {}",
                f.letter,
                if f.derived { "*" } else { " " },
                f.heading,
                f.decimals,
                if f.percent { "%" } else { "" },
                f.formula
                    .as_ref()
                    .map_or(String::new(), |x| format!("={} {:.2}", x.0, x.1)),
                show(r.rows.first()),
                show(r.rows.last())
            );
        }
        if let (Some(a), Some(b)) = (r.rows.first(), r.rows.last()) {
            println!("  from {} to {}", a.cells[0].at, b.cells[0].at);
        }
    }
}
