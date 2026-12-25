//! The app for a company's PC: one folder, one store, one address on 127.0.0.1.
pub mod auth;
pub mod http;
pub mod logs;
pub mod mirror;
pub mod office;
pub mod secret;
pub mod sqlite;
use office::{held, now, Office};
use std::path::PathBuf;
use std::sync::Arc;

pub struct Options {
    /// The company's own folder. Another company gets another folder.
    pub data: PathBuf,
    /// 0: any free port.
    pub port: u16,
}
/// Runs until Ctrl+C. `ready` gets the address once the app answers.
pub fn serve(o: Options, ready: impl FnOnce(&str)) -> Result<(), String> {
    let office = Arc::new(Office::open(&o.data)?);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let at = std::net::SocketAddr::from(([127, 0, 0, 1], o.port));
        let door = tokio::net::TcpListener::bind(at)
            .await
            .map_err(|e| format!("Port {} on this computer cannot be used: {e}", o.port))?;
        let port = door.local_addr().map_err(|e| e.to_string())?.port();
        let keeper = office.clone();
        tokio::spawn(async move {
            loop {
                let o = keeper.clone();
                let _ = tokio::task::spawn_blocking(move || nightly(&o)).await;
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            }
        });
        ready(&format!("http://127.0.0.1:{port}/"));
        axum::serve(door, http::router(http::App { office, port }))
            .with_graceful_shutdown(async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await
            .map_err(|e| e.to_string())
    })
}
/// One copy per day: at start-up when today has none, else in the first minutes after midnight.
fn nightly(o: &Office) {
    let day = now().today;
    if !o
        .data
        .join("backups")
        .join(format!("company-{day}.db"))
        .exists()
    {
        let t = std::time::Instant::now();
        let ok = o.backup(day, false).is_ok();
        o.log.line(
            "backup",
            if ok { 200 } else { 500 },
            t.elapsed().as_millis(),
        );
    }
    o.copy_of_the_night();
    held(&o.side).rest();
}
