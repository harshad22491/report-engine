//! The database password: in the Windows Credential Manager, elsewhere in a file only this user can read.
//! It is never in the store, never in a backup and never in a log.
use std::path::Path;

#[cfg(windows)]
mod place {
    use super::Path;
    fn entry(company: &str, _data: &Path) -> Result<keyring::Entry, String> {
        keyring::Entry::new(&format!("ReportEngine:{company}"), "database")
            .map_err(|e| e.to_string())
    }
    pub fn put(company: &str, data: &Path, secret: &str) -> Result<(), String> {
        entry(company, data)?
            .set_password(secret)
            .map_err(|e| e.to_string())
    }
    pub fn get(company: &str, data: &Path) -> Result<Option<String>, String> {
        match entry(company, data)?.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    pub fn drop(company: &str, data: &Path) -> Result<(), String> {
        match entry(company, data)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}
#[cfg(not(windows))]
mod place {
    use super::Path;
    use std::io::Write;
    fn file(company: &str, data: &Path) -> std::path::PathBuf {
        data.join(format!("database-{company}.secret"))
    }
    pub fn put(company: &str, data: &Path, secret: &str) -> Result<(), String> {
        let path = file(company, data);
        let half = path.with_extension("part");
        let _ = std::fs::remove_file(&half);
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let write = || {
            let mut f = o.open(&half)?;
            f.write_all(secret.as_bytes())?;
            f.sync_all()?;
            std::fs::rename(&half, &path)
        };
        write().map_err(|e| e.kind().to_string())
    }
    pub fn get(company: &str, data: &Path) -> Result<Option<String>, String> {
        match std::fs::read_to_string(file(company, data)) {
            Ok(s) => Ok(Some(s)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.kind().to_string()),
        }
    }
    pub fn drop(company: &str, data: &Path) -> Result<(), String> {
        match std::fs::remove_file(file(company, data)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.kind().to_string()),
            _ => Ok(()),
        }
    }
}
fn say(e: String) -> String {
    format!("The password could not be kept or read in this computer's own store: {e}")
}
pub fn put(company: &str, data: &Path, secret: &str) -> Result<(), String> {
    place::put(company, data, secret).map_err(say)
}
pub fn get(company: &str, data: &Path) -> Result<Option<String>, String> {
    place::get(company, data).map_err(say)
}
pub fn drop(company: &str, data: &Path) -> Result<(), String> {
    place::drop(company, data).map_err(say)
}
