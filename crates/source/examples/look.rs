//! `look <path or address> [SELECT ...] [from] [to]`: what is there, or the rows of one SELECT.
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let r = || -> source::Result<()> {
        let mut s = source::open(&a[0])?;
        println!("{} ({:?})", s.describe(), s.access()?);
        if let Some(q) = a.get(1) {
            let day = |i: usize| a.get(i).and_then(|d| d.parse().ok()).unwrap_or_default();
            let r = s.select(q, day(2), day(3))?;
            println!(
                "{} rows, {:.2} s, cut: {:?}",
                r.table.rows, r.seconds, r.cut
            );
            for c in &r.table.columns {
                println!(
                    "  {} {:?} {:?}",
                    c.name,
                    c.kind,
                    c.cells.iter().take(5).collect::<Vec<_>>()
                );
            }
            return Ok(());
        }
        let c = s.catalog()?;
        for t in &c.tables {
            println!(
                "{} rows {:?} columns {} indexes {:?}",
                t.name,
                t.rows,
                t.columns.len(),
                t.indexes
            );
        }
        println!("{} tables, {} links", c.tables.len(), c.links.len());
        Ok(())
    }();
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
