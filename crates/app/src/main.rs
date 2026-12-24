//! report-engine-app --data <folder> [--port 4870]
use std::path::PathBuf;
fn main() {
    let mut data: Option<PathBuf> = None;
    let mut port = 4870;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match (a.as_str(), args.next()) {
            ("--data", Some(v)) => data = Some(v.into()),
            ("--port", Some(v)) if v.parse::<u16>().is_ok() => port = v.parse().unwrap_or(port),
            _ => stop("Use: report-engine-app --data <folder of the company> [--port 4870]"),
        }
    }
    let Some(data) = data else {
        stop("Use: report-engine-app --data <folder of the company> [--port 4870]")
    };
    let ready =
        |url: &str| println!("The app is running. Open {url} in the browser on this computer.");
    if let Err(e) = app::server::serve(app::server::Options { data, port }, ready) {
        stop(&e);
    }
}
fn stop(why: &str) -> ! {
    eprintln!("{why}");
    std::process::exit(2);
}
