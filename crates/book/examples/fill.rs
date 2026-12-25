//! `fill book region.json out [--overwrite]`: writes the records of a region (as `regions --json` prints it) into a copy.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let run = || -> Result<(), String> {
        let [from, region, to] = [0, 1, 2].map(|i| args.get(i).cloned().unwrap_or_default());
        let bytes = std::fs::read(&from).map_err(|e| e.to_string())?;
        let text = std::fs::read_to_string(&region).map_err(|e| e.to_string())?;
        let region: model::Region = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let options = book::Options {
            overwrite: args.iter().any(|a| a == "--overwrite"),
        };
        let (out, notes) = book::write_with_notes(&bytes, &region, &region.rows, &options)?;
        notes.iter().for_each(|n| println!("{n}"));
        std::fs::write(&to, out).map_err(|e| e.to_string())
    };
    if let Err(e) = run() {
        println!("{e}");
        std::process::exit(1);
    }
}
