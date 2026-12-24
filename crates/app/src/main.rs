//! report-engine-app [--data <folder of the company>] [--port 4870] [--open]
//! Without --data: the folder `data` beside the program. --open shows the app in the browser.
use std::path::PathBuf;
const USE: &str = "Use: report-engine-app [--data <folder of the company>] [--port 4870] [--open]";
fn main() {
    let beside = |p: PathBuf| p.with_file_name("data");
    let mut data = std::env::current_exe().map(beside).unwrap_or_default();
    let (mut port, mut open) = (4870, false);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--open" => open = true,
            "--data" => data = args.next().unwrap_or_else(|| stop(USE)).into(),
            "--port" => {
                let n = args.next().and_then(|v| v.parse().ok());
                port = n.unwrap_or_else(|| stop(USE))
            }
            _ => stop(USE),
        }
    }
    let ready = |url: &str| {
        println!("The app is running. Open {url} in the browser on this computer.");
        if open {
            show(url);
        }
    };
    if let Err(e) = app::server::serve(app::server::Options { data, port }, ready) {
        stop(&e);
    }
}
/// The person's own browser. When it does not open, the address above still works.
fn show(url: &str) {
    let (program, first): (&str, &[&str]) = if cfg!(windows) {
        ("rundll32", &["url.dll,FileProtocolHandler"])
    } else if cfg!(target_os = "macos") {
        ("open", &[])
    } else {
        ("xdg-open", &[])
    };
    let _ = std::process::Command::new(program)
        .args(first)
        .arg(url)
        .spawn();
}
fn stop(why: &str) -> ! {
    eprintln!("{why}");
    std::process::exit(2);
}
