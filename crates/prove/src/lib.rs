//! Setting a company up with an analyst: somebody (a person, or an AI on the developer's PC) writes
//! one SELECT per report, and the old workbooks decide whether it is right.
//!
//! `open` makes a work folder that holds everything the analyst may see, `ask` and `see` answer
//! questions, `prove` marks a definition. The latest dates of every report are kept aside: `open` never
//! shows them and `prove` says only how much of them is right. The daily app needs none of this.
pub mod accept;
pub mod alarm;
pub mod ask;
pub mod cover;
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
pub mod prove;
pub mod span;
pub mod ties;
pub mod values;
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
