//! Setting a company up with an analyst: somebody (a person, or an AI on the developer's PC) writes
//! one SELECT per report, and the old workbooks decide whether it is right.
//!
//! `open` makes a work folder that holds everything the analyst may see, `ask` and `see` answer
//! questions, `prove` marks a definition. The latest dates of every report are kept aside: `open` never
//! shows them and `prove` says only how much of them is right. The daily app needs none of this.
/// What the commands print. Somebody may close the pipe (`engine prove | head`): the work goes on and ends
/// quietly, for `prove` has results to keep. The macros of the same names in `std` would panic.
pub mod out {
    use std::cell::RefCell;
    use std::io::Write;
    thread_local!(static HELD: RefCell<Option<String>> = const { RefCell::new(None) });
    pub fn put(s: &str, error: bool) {
        let held = HELD.with(|h| h.borrow_mut().as_mut().map(|h| h.push_str(s)).is_some());
        if !held {
            let _ = match error {
                true => std::io::stderr().write_all(s.as_bytes()),
                false => std::io::stdout().write_all(s.as_bytes()),
            };
        }
    }
    /// Everything `f` prints on this thread, as a text.
    pub fn held<T>(f: impl FnOnce() -> T) -> (T, String) {
        let before = HELD.with(|h| h.replace(Some(String::new())));
        let r = f();
        (r, HELD.with(|h| h.replace(before)).unwrap_or_default())
    }
}
macro_rules! print {
    ($($a:tt)*) => { $crate::out::put(&format!($($a)*), false) };
}
macro_rules! println {
    () => { $crate::out::put("\n", false) };
    ($($a:tt)*) => { $crate::out::put(&(format!($($a)*) + "\n"), false) };
}
macro_rules! eprintln {
    ($($a:tt)*) => { $crate::out::put(&(format!($($a)*) + "\n"), true) };
}

pub mod accept;
pub mod alarm;
pub mod ask;
pub mod cover;
pub mod dates;
pub mod def;
pub mod ditto;
pub mod filed;
pub mod habits;
pub mod hint;
pub mod join;
pub mod look;
pub mod mask;
pub mod narrow;
pub mod open;
pub mod plain;
pub mod probe;
pub mod prove;
pub mod span;
pub mod ties;
pub mod values;
pub mod whose;
pub mod words;
pub mod work;

pub type Res<T> = Result<T, String>;
pub(crate) fn text<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// The commands of this crate, one per line.
pub const HELP: &str = "\
engine setup                                   what to type to set a company up with an AI analyst
engine open --db PLACE --books DIR --work DIR  make the work folder  [--mask] [--scale] [--show T.C] [--hide T.C] [--no-find] [--apart]
engine ask \"SELECT ...\"                        one guarded SELECT  [--rows 40, at most 5000] [--from D --to D]
engine where VALUE...                          columns of the database that hold these values
engine where --heading \"H\" --report R          columns that hold what staff wrote under a heading
engine prove [REPORT...]                       check reports/<name>.toml + .sql against the workbooks  [--out FILE] [--examples N|all]
ask, where and prove run inside the work folder, or take --work DIR.";

/// Runs the subcommands of this crate; `None` when the first word is not one of them.
pub fn cli(a: &[String]) -> Option<Res<()>> {
    let first = a.first().map(String::as_str)?;
    // a mistake of our own: where, and never what was in hand when a folder is masked
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |i| match mask::seen() {
            true => eprintln!(
                "engine stopped by a mistake of its own at {}. The folder is masked, so no more is said; tell whoever looks after the engine.",
                i.location().map_or(String::new(), |l| format!("{}:{}", l.file(), l.line()))
            ),
            false => before(i),
        }));
    });
    let help = a[1..].iter().any(|x| x == "--help" || x == "-h");
    let r = match first {
        "setup" | "open" | "ask" | "where" | "prove" if help => {
            println!("{HELP}");
            Ok(())
        }
        "setup" => {
            print!("{}", open::how());
            Ok(())
        }
        "open" => open::open(&a[1..]),
        "ask" => ask::ask(&a[1..]),
        "where" => ask::find_values(&a[1..]),
        "prove" => prove::prove(&a[1..]),
        "analyst" => {
            println!("{HELP}");
            Ok(())
        }
        _ => return None,
    };
    Some(r)
}

/// Words and `--flags` of a command line. `single`: flags without a value.
pub(crate) struct Args {
    pub words: Vec<String>,
    flags: Vec<(String, String)>,
}
impl Args {
    pub fn new(a: &[String], single: &[&str]) -> Res<Args> {
        let (mut words, mut flags, mut i) = (vec![], vec![], 0);
        while i < a.len() {
            if let Some(f) = a[i].strip_prefix("--").filter(|f| !f.is_empty()) {
                if single.contains(&f) {
                    flags.push((f.to_string(), String::new()));
                } else {
                    i += 1;
                    let v = a.get(i).ok_or(format!("--{f} needs a value"))?;
                    flags.push((f.to_string(), v.clone()));
                }
            } else {
                words.push(a[i].clone());
            }
            i += 1;
        }
        Ok(Args { words, flags })
    }
    pub fn get(&self, n: &str) -> Option<&str> {
        self.flags
            .iter()
            .rev()
            .find(|f| f.0 == n)
            .map(|f| f.1.as_str())
    }
    pub fn all(&self, n: &str) -> Vec<String> {
        self.flags
            .iter()
            .filter(|f| f.0 == n)
            .map(|f| f.1.clone())
            .collect()
    }
    pub fn has(&self, n: &str) -> bool {
        self.get(n).is_some()
    }
    pub fn only(&self, known: &[&str]) -> Res<()> {
        match self.flags.iter().find(|f| !known.contains(&f.0.as_str())) {
            Some(f) => Err(format!(
                "--{} is not known here; `engine analyst` lists the commands",
                f.0
            )),
            None => Ok(()),
        }
    }
}
/// Letters and digits in capitals: how two headings are compared.
pub(crate) fn bare(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '%' | '/' | '#' | '+'))
        .flat_map(char::to_uppercase)
        .collect()
}
