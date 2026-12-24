//! A line per thing that happened, for whoever looks after the app. Never a value, a name, a rule or a password:
//! only which action, how it ended and how long it took.
use chrono::Utc;
use serde_json::json;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const KEEP: usize = 30;
pub struct Log {
    dir: PathBuf,
    lock: Mutex<()>,
}
impl Log {
    pub fn new(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        Log {
            dir,
            lock: Mutex::new(()),
        }
    }
    pub fn line(&self, what: &str, status: u16, ms: u128) {
        let _held = self.lock.lock();
        let now = Utc::now();
        let path = self.dir.join(format!("{}.log", now.format("%Y-%m-%d")));
        let new = !path.exists();
        let line = json!({"at": super::sqlite::stamp(now), "what": what, "status": status, "ms": ms as u64});
        let file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path);
        if let Ok(mut f) = file {
            let _ = writeln!(f, "{line}");
        }
        if new {
            tidy(&self.dir, ".log", KEEP);
        }
    }
}
/// Keep the newest files with this ending; names sort by date.
pub fn tidy(dir: &std::path::Path, ending: &str, keep: usize) {
    let Ok(all) = std::fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<_> = all
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(ending))
        .collect();
    names.sort();
    let n = names.len().saturating_sub(keep);
    for p in &names[..n] {
        let _ = std::fs::remove_file(p);
    }
}
