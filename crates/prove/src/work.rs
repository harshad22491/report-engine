//! The two folders of a set-up: the work folder the analyst sees, and the private one it does not
//! (where the database is, where the workbooks are, which dates are kept aside, what masks stand for).
use crate::span::span_of;
use crate::{text, Res};
use chrono::NaiveDate;
use find::reg::Reg;
use model::Region;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Private {
    pub db: String,
    pub books: PathBuf,
    pub mask: bool,
    pub scale: bool,
    pub show: Vec<String>,
    pub hide: Vec<String>,
    pub secret: u64,
    pub reports: Vec<Report>,
}
/// What `open` decided about one list of the workbooks.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Report {
    /// File name in the work folder: `dispatch-jul`.
    pub name: String,
    pub region: String,
    /// More lists that are the same report: other months, on other sheets or in other files.
    #[serde(default)]
    pub more: Vec<String>,
    /// They are one list per sheet (a branch, a shift), with the same dates: the heading `Sheet` tells them apart.
    #[serde(default)]
    pub sheets: bool,
    /// The heading that says which report date a line belongs to.
    pub day: Option<String>,
    /// First report date that is kept aside. None: every fourth line is.
    pub cut: Option<NaiveDate>,
}
impl Report {
    /// The same with the names in its labels hidden, to go with `Mask::region`.
    pub fn told(&self, m: &mut crate::mask::Mask) -> Report {
        let mut r = self.clone();
        r.region = m.place(&r.region);
        r.more = r.more.iter().map(|x| m.place(x)).collect();
        r.day = r.day.map(|h| m.heading(&h));
        r
    }
    /// The lines of all its lists.
    pub fn whole(&self, all: &[Region]) -> Res<Region> {
        Ok(crate::join::together(&self.parts(all)?, self.sheets))
    }
    /// Every list of the workbooks this report stands for.
    pub fn parts<'a>(&self, all: &'a [Region]) -> Res<Vec<&'a Region>> {
        std::iter::once(&self.region)
            .chain(&self.more)
            .map(|id| {
                all.iter().find(|g| g.id == *id).ok_or_else(|| {
                    format!(
                        "{}: the workbooks have changed; run `engine open` again",
                        self.name
                    )
                })
            })
            .collect()
    }
}
pub struct Work {
    pub dir: PathBuf,
    pub private: PathBuf,
    pub p: Private,
}

fn home() -> Res<PathBuf> {
    if let Some(h) = std::env::var_os("REPORT_ENGINE_HOME") {
        return Ok(h.into());
    }
    let h = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .ok_or("this account has no home folder; set REPORT_ENGINE_HOME")?;
    Ok(PathBuf::from(h).join(".report-engine"))
}
/// A folder only this account can read.
fn own(dir: &Path) -> Res<()> {
    std::fs::create_dir_all(dir).map_err(text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(text)?;
    }
    Ok(())
}
pub fn random() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

impl Work {
    pub fn create(dir: &Path, p: Private) -> Res<Work> {
        std::fs::create_dir_all(dir).map_err(text)?;
        let mark = dir.join("engine.id");
        let id = match std::fs::read_to_string(&mark) {
            Ok(id) if good(id.trim()) => id.trim().to_string(),
            _ => {
                if std::fs::read_dir(dir).map_err(text)?.next().is_some() {
                    return Err(format!(
                        "{} is not empty and is no work folder; name a new one",
                        dir.display()
                    ));
                }
                let id = format!("{:016x}", random());
                std::fs::write(&mark, &id).map_err(text)?;
                id
            }
        };
        let private = home()?.join(id);
        own(&private)?;
        let w = Work {
            dir: dir.to_path_buf(),
            private,
            p,
        };
        w.keep("private.json", &w.p)?;
        Ok(w)
    }
    /// `--work DIR`, else this folder or the nearest one above it that is a work folder.
    pub fn find(at: Option<&str>) -> Res<Work> {
        let start = match at {
            Some(d) => PathBuf::from(d),
            None => std::env::current_dir().map_err(text)?,
        };
        let dir = start
            .ancestors()
            .find(|d| d.join("engine.id").is_file())
            .ok_or(
                "this is no work folder; go into the one `engine open` made, or give --work DIR",
            )?
            .to_path_buf();
        let id = std::fs::read_to_string(dir.join("engine.id")).map_err(text)?;
        if !good(id.trim()) {
            return Err("engine.id is damaged".into());
        }
        let private = home()?.join(id.trim());
        let mut w = Work {
            dir,
            private,
            p: Private::default(),
        };
        w.p = w.kept("private.json").ok_or(
            "this work folder was opened on another PC or account; run `engine open` again",
        )?;
        Ok(w)
    }
    pub fn keep<T: Serialize>(&self, name: &str, v: &T) -> Res<()> {
        std::fs::write(
            self.private.join(name),
            serde_json::to_vec(v).map_err(text)?,
        )
        .map_err(text)
    }
    pub fn kept<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        serde_json::from_slice(&std::fs::read(self.private.join(name)).ok()?).ok()
    }
    pub fn write(&self, name: &str, s: &str) -> Res<()> {
        let p = self.dir.join(name);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(text)?;
        }
        std::fs::write(&p, s).map_err(|e| format!("{}: {e}", p.display()))
    }
    pub fn regions(&self) -> Res<Vec<Region>> {
        if !self.p.mask {
            return regions(&self.p.books);
        }
        // names of files and folders can be names of people
        let (r, said) = crate::out::held(|| regions(&self.p.books));
        if !said.is_empty() {
            eprintln!("Some workbooks could not be read; the person who opened this folder can run `engine prove` without the analyst and see which.");
        }
        r.map_err(|_| "the folder with the workbooks cannot be read".into())
    }
    /// By the name of its files, or a part of its name or region.
    pub fn report(&self, n: &str) -> Res<&Report> {
        let low = n.to_lowercase();
        let low = low.trim_end_matches(".toml").trim_end_matches(".sql");
        let exact = self.p.reports.iter().find(|r| r.name == low);
        let mut near = self
            .p
            .reports
            .iter()
            .filter(|r| r.name.contains(low) || r.region.to_lowercase().contains(low));
        exact
            .or_else(|| near.next().filter(|_| near.next().is_none()))
            .ok_or_else(|| {
                let all: Vec<&str> = self.p.reports.iter().map(|r| r.name.as_str()).collect();
                format!("no single report \"{n}\"; there are: {}", all.join(", "))
            })
    }
}
fn good(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn regions(dir: &Path) -> Res<Vec<Region>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
        .map(|f| f.path())
        .filter(|p| {
            let ext = p
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let hidden = p
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("~$"));
            !hidden && ["xlsx", "xlsm", "xls", "xlsb"].contains(&ext.as_str())
        })
        .collect();
    files.sort();
    let mut books = vec![];
    for p in &files {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let b = book::read(&name, &std::fs::read(p).map_err(text)?);
        if let Some(why) = &b.problem {
            eprintln!("{name}: {why}");
        }
        books.push(b);
    }
    let mut all = book::regions(&books);
    all.iter_mut().for_each(crate::ditto::fill);
    Ok(all)
}

/// The day field and the dates kept aside: the latest quarter, at least one of them.
pub fn split(reg: &mut Reg) -> (Option<String>, Option<NaiveDate>) {
    let Some(day) = crate::filed::choose(reg) else {
        return (None, None);
    };
    if reg.day != Some(day) {
        reg.set_day(Some(day));
    }
    let mut days: Vec<NaiveDate> = vec![];
    if let Some(s) = span_of(&*reg) {
        // a slip of the finger (2062 for 2026) is not the latest date
        days.extend((0..reg.n()).filter(|l| !s.odd[*l]).filter_map(|l| reg.d[l]));
    }
    days.sort();
    days.dedup();
    let cut = (days.len() >= 2).then(|| days[days.len() - days.len().div_ceil(4)]);
    (Some(reg.f[day].heading.clone()), cut)
}
/// Per line of `reg`: is it kept aside?
pub fn aside(reg: &mut Reg, r: &Report) -> Vec<bool> {
    let day = r
        .day
        .as_ref()
        .and_then(|h| reg.f.iter().position(|f| f.heading == *h));
    reg.set_day(day);
    // a line without a date, or with an odd one, goes with the one above it
    let near = span_of(reg).map_or(vec![None; reg.n()], |s| s.near);
    (0..reg.n())
        .map(|i| match r.cut {
            Some(cut) => near[i].is_none_or(|d| d >= cut),
            None => i % 4 == 3,
        })
        .collect()
}
