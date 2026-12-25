//! net folder...: each folder holds old.xlsx, new.xlsx, region.json and new.json; says what the check finds.
fn main() {
    for d in std::env::args().skip(1) {
        let read = |f: &str| std::fs::read(format!("{d}/{f}")).expect("a case has four files");
        let region = serde_json::from_slice(&read("region.json")).expect("a region");
        let new: Vec<model::Record> = serde_json::from_slice(&read("new.json")).expect("records");
        let t = std::time::Instant::now();
        let found = check::check(&read("old.xlsx"), &read("new.xlsx"), &region, &new);
        let faults = found.faults;
        let name = d
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_string();
        println!(
            "{} {name} ({} ms)",
            if faults.is_empty() { "pass" } else { "STOP" },
            t.elapsed().as_millis()
        );
        for u in &found.unsure {
            println!("    unsure: {u}");
        }
        for f in faults.iter().take(4) {
            println!("    [{}] {f}", f.kind.name());
        }
        if faults.len() > 4 {
            println!("    ... {} in all", faults.len());
        }
    }
}
