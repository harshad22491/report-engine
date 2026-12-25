//! A company opened with `--mask`: no word of a masked column may come out of any command, or stand in any file
//! of the work folder. Names, workbooks and database are made while the test runs.
use chrono::{Datelike, Days, NaiveDate};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

/// A word nobody uses, always the same for the same number.
fn word(mut n: usize) -> String {
    let (c, v) = (b"QWJKVZHG", b"aouy");
    n = n * 7919 + 13;
    let mut s = String::new();
    for i in 0..3 {
        let x = c[n % 8] as char;
        s.push(if i == 0 { x } else { x.to_ascii_lowercase() });
        s.push(v[n / 8 % 4] as char);
        n = n / 32 + i * 5 + 1;
    }
    s + ["rq", "vk", "jh", "wz"][n % 4]
}
fn person(i: usize) -> String {
    format!("{} {}", word(i), word(i + 100))
}
/// As the party is called in full.
fn party(i: usize) -> String {
    match i {
        5 => format!("Qy {}", person(5)),
        7 => format!("{} Quillo Production", person(7)),
        10..=30 => format!("{} Vendrio", person(i)),
        _ => person(i),
    }
}
fn phone(i: usize) -> i64 {
    7_000_000_011 + i as i64 * 104_729_317 % 2_900_000_000
}
fn day(i: usize) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 4, 1).unwrap() + Days::new(i as u64)
}
const BILLS: usize = 360;
struct Bill {
    no: String,
    day: NaiveDate,
    party: usize,
    amount: f64,
    note: String,
}
fn bill(i: usize) -> Bill {
    let party = i * i % 37;
    Bill {
        no: format!("B-{}", 1000 + i),
        day: day(i / 3),
        party,
        amount: 100.0 + (i * 37 % 1000) as f64 + 0.25,
        note: match i % 9 {
            4 => format!("ask {}", word(party + 100)),
            7 => format!("{}s brother came", word(party)),
            _ => String::new(),
        },
    }
}

// a workbook without any library: a ZIP of plain parts
fn crc(b: &[u8]) -> u32 {
    !b.iter().fold(!0u32, |c, x| {
        (0..8).fold(c ^ *x as u32, |c, _| {
            (c >> 1) ^ (0xEDB8_8320 & (!(c & 1)).wrapping_add(1))
        })
    })
}
fn zip(parts: &[(String, String)]) -> Vec<u8> {
    let (mut out, mut list) = (vec![], vec![]);
    for (name, body) in parts {
        let at = out.len() as u32;
        let mut head = vec![20u8, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        head.extend(crc(body.as_bytes()).to_le_bytes());
        head.extend((body.len() as u32).to_le_bytes());
        head.extend((body.len() as u32).to_le_bytes());
        head.extend((name.len() as u16).to_le_bytes());
        head.extend([0, 0]);
        out.extend(b"PK\x03\x04");
        out.extend(&head);
        out.extend(name.as_bytes());
        out.extend(body.as_bytes());
        list.extend(b"PK\x01\x02\x14\x00");
        list.extend(&head);
        list.extend([0; 10]);
        list.extend(at.to_le_bytes());
        list.extend(name.as_bytes());
    }
    let at = out.len() as u32;
    let n = (parts.len() as u16).to_le_bytes();
    out.extend(&list);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(n);
    out.extend(n);
    out.extend((list.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    out
}
enum C {
    T(String),
    N(f64),
    D(NaiveDate),
}
fn book(path: &Path, sheets: &[(String, Vec<Vec<C>>)]) {
    let ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let pack = "http://schemas.openxmlformats.org/package/2006";
    let mut parts = vec![];
    let (mut list, mut links, mut types) = (String::new(), String::new(), String::new());
    for (i, (name, rows)) in sheets.iter().enumerate() {
        let k = i + 1;
        list += &format!("<sheet name=\"{name}\" sheetId=\"{k}\" r:id=\"r{k}\"/>");
        links += &format!("<Relationship Id=\"r{k}\" Type=\"{rel}/worksheet\" Target=\"worksheets/sheet{k}.xml\"/>");
        types += &format!("<Override PartName=\"/xl/worksheets/sheet{k}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>");
        let mut x = String::new();
        for (r, row) in rows.iter().enumerate() {
            x += &format!("<row r=\"{}\">", r + 1);
            for (c, v) in row.iter().enumerate() {
                let at = format!("{}{}", (b'A' + c as u8) as char, r + 1);
                x += &match v {
                    C::T(t) if t.is_empty() => continue,
                    C::T(t) => format!("<c r=\"{at}\" t=\"inlineStr\"><is><t>{t}</t></is></c>"),
                    C::N(n) => format!("<c r=\"{at}\"><v>{n}</v></c>"),
                    C::D(d) => format!(
                        "<c r=\"{at}\" s=\"1\"><v>{}</v></c>",
                        d.num_days_from_ce() - 693_594
                    ),
                };
            }
            x += "</row>";
        }
        parts.push((
            format!("xl/worksheets/sheet{k}.xml"),
            format!("<worksheet xmlns=\"{ns}\"><sheetData>{x}</sheetData></worksheet>"),
        ));
    }
    links += &format!("<Relationship Id=\"s\" Type=\"{rel}/styles\" Target=\"styles.xml\"/>");
    let put = |n: &str, b: String| (n.to_string(), b);
    parts.push(put("[Content_Types].xml", format!("<Types xmlns=\"{pack}/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>{types}</Types>")));
    parts.push(put("_rels/.rels", format!("<Relationships xmlns=\"{pack}/relationships\"><Relationship Id=\"w\" Type=\"{rel}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>")));
    parts.push(put(
        "xl/workbook.xml",
        format!("<workbook xmlns=\"{ns}\" xmlns:r=\"{rel}\"><sheets>{list}</sheets></workbook>"),
    ));
    parts.push(put(
        "xl/_rels/workbook.xml.rels",
        format!("<Relationships xmlns=\"{pack}/relationships\">{links}</Relationships>"),
    ));
    parts.push(put("xl/styles.xml", format!("<styleSheet xmlns=\"{ns}\"><fonts count=\"1\"><font/></fonts><fills count=\"1\"><fill/></fills><borders count=\"1\"><border/></borders><cellStyleXfs count=\"1\"><xf/></cellStyleXfs><cellXfs count=\"2\"><xf numFmtId=\"0\"/><xf numFmtId=\"14\" applyNumberFormat=\"1\"/></cellXfs></styleSheet>")));
    std::fs::write(path, zip(&parts)).unwrap();
}

struct Company {
    dir: PathBuf,
    /// Every real word and number of the masked columns, small letters.
    secret: BTreeSet<String>,
    out: Vec<(String, String)>,
}
impl Drop for Company {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
fn runs(s: &str) -> impl Iterator<Item = String> + '_ {
    let b: Vec<char> = s.chars().collect();
    let kind = |c: char| {
        if c.is_alphabetic() {
            1
        } else if c.is_ascii_digit() {
            2
        } else {
            0
        }
    };
    let mut out = vec![String::new()];
    for (i, c) in b.iter().enumerate() {
        if i > 0 && kind(b[i - 1]) != kind(*c) {
            out.push(String::new());
        }
        out.last_mut().unwrap().extend(c.to_lowercase());
    }
    out.into_iter()
}
impl Company {
    fn make() -> Company {
        let dir = std::env::temp_dir().join(format!("prove-masked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("books")).unwrap();
        std::env::set_var("REPORT_ENGINE_HOME", dir.join("home"));
        let con = rusqlite::Connection::open(dir.join("a.db")).unwrap();
        con.execute_batch("CREATE TABLE party (id INTEGER PRIMARY KEY, party_nm TEXT, tel INTEGER, gstin TEXT, grade TEXT);
            CREATE TABLE bill (no TEXT, dt DATE, party INTEGER, amt DECIMAL(10,2), remark TEXT, dead INTEGER)").unwrap();
        let tax = |i: usize| {
            format!(
                "27{}{}{}1Z5",
                &(word(i) + "QQQ").to_uppercase()[..5],
                1234 + i,
                "F"
            )
        };
        let mut secret = BTreeSet::new();
        for i in 0..37 {
            con.execute(
                "INSERT INTO party VALUES (?1, ?2, ?3, ?4, ?5)",
                (
                    i as i64,
                    party(i),
                    phone(i),
                    tax(i),
                    ["regular", "export"][i % 2],
                ),
            )
            .unwrap();
            secret.extend(
                [word(i), word(i + 100), phone(i).to_string(), tax(i)].map(|w| w.to_lowercase()),
            );
        }
        // two letters are a name as well
        secret.insert("qy".into());
        // words of the trade, though firms are called so: many firms, a status, remarks
        con.execute_batch(
            "ALTER TABLE bill ADD COLUMN step TEXT;
            ALTER TABLE bill ADD COLUMN by_sm TEXT;
            ALTER TABLE bill ADD COLUMN txt TEXT",
        )
        .unwrap();
        let head = || {
            ["BILL NO", "DATE", "PARTY", "PHONE", "AMOUNT", "NOTE"]
                .iter()
                .map(|h| C::T(h.to_string()))
                // a column headed by somebody's name
                .chain([C::T(person(3).to_uppercase())])
                .collect::<Vec<C>>()
        };
        let mut sheets: Vec<(String, Vec<Vec<C>>)> = vec![];
        for i in 0..BILLS {
            let b = bill(i);
            con.execute(
                "INSERT INTO bill (no, dt, party, amt, remark, dead) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                (
                    &b.no,
                    b.day.to_string(),
                    b.party as i64,
                    b.amount,
                    &b.note,
                    i % 10 == 9,
                ),
            )
            .unwrap();
            con.execute(
                "UPDATE bill SET step = ?1, by_sm = ?2, txt = ?3 WHERE no = ?4",
                (
                    ["quillo done", "quillo wait", "in quillo", "ready"][i % 4],
                    ["PM", "DS", "VY"][i % 3],
                    format!("Please torbit it {i} times"),
                    &format!("B-{}", 1000 + i),
                ),
            )
            .unwrap();
            if i % 10 == 9 || i == 77 {
                continue;
            }
            let month = b.day.format("%b").to_string();
            if sheets.last().is_none_or(|s| s.0 != month) {
                sheets.push((month, vec![head()]));
            }
            let wrong = if i % 50 == 8 {
                party(b.party + 1)
            } else {
                party(b.party)
            };
            sheets.last_mut().unwrap().1.push(vec![
                C::T(b.no),
                C::D(b.day),
                C::T(wrong.to_uppercase()),
                C::N(phone(b.party) as f64),
                C::N(b.amount),
                C::T(b.note),
                C::N(b.amount * 2.0),
            ]);
        }
        let books = dir.join("books");
        book(&books.join(format!("Bills {}.xlsx", person(1))), &sheets);
        // a sheet called after somebody
        let mut own = vec![vec![
            C::T("BILL NO".into()),
            C::T("DATE".into()),
            C::T("SUM".into()),
            C::T("PRODUCTION".into()),
            C::T("VENDRIO".into()),
            C::T("QUILLO WT".into()),
            C::T("TORBIT".into()),
            C::T(format!("{} QTY", word(4).to_uppercase())),
        ]];
        for b in (0..BILLS).map(bill).filter(|b| b.party % 4 == 0) {
            let n = |k: f64| C::N(b.amount * k);
            own.push(vec![
                C::T(b.no.clone()),
                C::D(b.day),
                C::N(b.amount),
                n(3.0),
                n(4.0),
                n(5.0),
                n(6.0),
                n(7.0),
            ]);
        }
        book(&books.join("Accounts.xlsx"), &[(person(2), own)]);
        Company {
            dir,
            secret,
            out: vec![],
        }
    }
    fn run(&mut self, words: &[&str]) -> String {
        let mut a: Vec<String> = words.iter().map(|s| s.to_string()).collect();
        if a[0] != "open" {
            a.extend(["--work".into(), self.work().display().to_string()]);
        }
        let (r, mut t) = prove::out::held(|| prove::cli(&a).unwrap());
        if let Err(e) = r {
            t += &e;
        }
        // where the test keeps its folder is no secret
        let t = t.replace(&self.dir.display().to_string(), "DIR");
        self.out.push((words.join(" "), t.clone()));
        t
    }
    fn work(&self) -> PathBuf {
        self.dir.join("work")
    }
    fn files(&self) -> Vec<(String, String)> {
        let (mut out, mut dirs) = (vec![], vec![self.work()]);
        while let Some(d) = dirs.pop() {
            for f in std::fs::read_dir(d).unwrap().flatten() {
                let p = f.path();
                if p.is_dir() {
                    dirs.push(p);
                    continue;
                }
                let name = p.strip_prefix(self.work()).unwrap().display().to_string();
                let text = std::fs::read_to_string(&p).unwrap();
                out.push((name.clone(), format!("{name}\n{text}")));
            }
        }
        out
    }
    /// Real words in what came out, whole or as the beginning of one.
    fn leaks(&self) -> Vec<String> {
        let mut out = vec![];
        for (what, text) in self.out.iter().chain(&self.files()) {
            for r in runs(text).collect::<HashSet<_>>() {
                let long = r.len() >= 5 && r.bytes().all(|b| b.is_ascii_digit());
                let part = |w: &String| (r.len() >= 4 || long) && w.starts_with(&r) && r.len() > 3;
                if self.secret.contains(&r) || self.secret.iter().any(part) {
                    out.push(format!("{r}  in  {what}\n{text}"));
                }
            }
        }
        out
    }
    fn write(&self, name: &str, s: &str) {
        std::fs::write(self.work().join("reports").join(name), s).unwrap();
    }
}

#[test]
fn no_real_word_comes_out_of_a_masked_folder() {
    let mut c = Company::make();
    prove::out::held(|| prove::cli(&["analyst".into()]));
    // everything is made up here: say what failed
    std::panic::set_hook(Box::new(|i| std::eprintln!("{i}")));
    let dir = c.dir.clone();
    let at = |s: &str| dir.join(s).display().to_string();
    let (db, books, work) = (at("a.db"), at("books"), at("work"));
    let t = c.run(&[
        "open", "--db", &db, "--books", &books, "--work", &work, "--mask",
    ]);
    assert!(t.contains("Done."), "{t}");
    assert!(t.contains("bill.by_sm (DS, PM, VY)"), "{t}");
    let files = c.files();
    // headings are read by people: only a name in them is masked
    let of = (files.iter())
        .find(|f| f.0.starts_with("reports/accounts") && f.0.ends_with(".md"))
        .unwrap();
    for h in ["PRODUCTION", "VENDRIO", "QUILLO WT", "TORBIT"] {
        assert!(of.1.contains(&format!("## {h} ")), "{h}: {}", of.1);
    }
    let own = (of.1.lines()).find(|l| l.contains(" QTY ")).unwrap();
    assert!(own.starts_with("## X"), "{own}");
    let steps = c.run(&["ask", "SELECT step, count(*) FROM bill GROUP BY 1"]);
    assert!(steps.contains("quillo done"), "{steps}");
    let bills = files
        .iter()
        .find(|f| f.0.starts_with("books/bills"))
        .expect("the list of bills");
    let name = bills.0["books/".len()..]
        .trim_end_matches(".csv")
        .to_string();
    // a line whose party has two words, as it is shown
    let line: Vec<&str> = bills.1.lines().nth(3).unwrap().split(',').collect();
    let (shown, tel, no) = (
        line[3].to_string(),
        line[4].to_string(),
        line[1].to_string(),
    );
    let head: Vec<&str> = bills.1.lines().nth(1).unwrap().split(',').collect();
    assert!(
        shown.starts_with('X') && head[7].starts_with('X'),
        "{line:?} {head:?}"
    );
    let one = shown.split(' ').next().unwrap().to_string();

    // the made-up word finds its person
    let q = |w: &str| format!("SELECT count(*) n FROM party WHERE upper(party_nm) = '{w}'");
    assert!(c.run(&["ask", &q(&shown)]).contains("n\n1\n"));
    assert!(c.run(&["where", &shown]).contains("party.party_nm"));
    assert!(c.run(&["where", &tel]).contains("party.tel"));

    let name_is = format!("upper(party_nm) = '{shown}'");
    for q in [
        "SELECT * FROM party".to_string(),
        "SELECT party_nm || '-' || tel, upper(party_nm), gstin FROM party".into(),
        "SELECT group_concat(party_nm) FROM party".into(),
        "SELECT CAST(tel AS REAL) t, tel + 0.0 u, tel || '' v FROM party".into(),
        "SELECT remark, count(*) FROM bill GROUP BY 1".into(),
        // the database repeats the statement, or names a column after it
        format!("SELECT nothing FROM party WHERE {name_is}"),
        format!("SELECT * FROM party WHERE {name_is} GROUP"),
        format!("SELECT count(*), {name_is} FROM party GROUP BY 2"),
        format!("SELECT no_function('{shown}') FROM party"),
        format!("SELECT substr('{shown}') FROM party"),
        format!("SELECT '{shown}' -> 'x' FROM party"),
        format!("SELECT \"{shown}\" FROM party"),
        format!("SELECT * FROM nowhere WHERE a = '{shown}'"),
        format!("SELECT * FROM party WHERE {name_is}; SELECT 1"),
        format!("DELETE FROM party WHERE {name_is}"),
        format!("SELECT * FROM party WHERE {name_is} AND strftime('%Y', '{one}') = '{one}'"),
        format!("SELECT * FROM party WHERE party_nm = '{shown}'"),
        format!("SELECT * FROM party WHERE party_nm LIKE '%{one}%' OR party_nm = 'o''{one}'"),
        format!("SELECT 1 \"It's {one}\" FROM party WHERE {name_is}"),
        // cut and joined
        "SELECT substr(party_nm, 1, 1) a, substr(party_nm, 2, 1) b FROM party".into(),
        "SELECT substr(party_nm, 1, 4) a FROM party".into(),
        "SELECT replace(party_nm, 'a', '-') a FROM party".into(),
        "SELECT replace(party_nm, ' ', '') a FROM party".into(),
        "SELECT substr(tel, 1, 5) a, substr(tel, 6) b FROM party".into(),
        "WITH p AS (SELECT upper(party_nm) AS q FROM party) SELECT substr(q, 1, 1) FROM p".into(),
        "SELECT hex(party_nm), unicode(party_nm) FROM party".into(),
        "SELECT count(*) FROM party WHERE party_nm LIKE 'Q%'".into(),
        "SELECT count(*) FROM party WHERE party_nm > 'M'".into(),
        "SELECT CASE WHEN party_nm < 'M' THEN 1 ELSE 2 END FROM party".into(),
    ] {
        c.run(&["ask", &q]);
        c.run(&["ask", &q, "--rows", "3"]);
    }
    for (q, no) in [
        ("SELECT substr(party_nm, 1, 1) a FROM party", "?"),
        ("SELECT hex(party_nm) a FROM party", "refused"),
        ("SELECT 1 FROM party WHERE party_nm LIKE 'Q%'", "refused"),
        (
            "SELECT grade, substr(grade, 1, 1) b FROM party WHERE grade LIKE 'r%'",
            "regular\tr",
        ),
    ] {
        let t = c.run(&["ask", q]);
        assert!(t.contains(no), "{q}\n{t}");
        assert!(
            !t.lines()
                .any(|l| l.len() == 1 && l.chars().all(char::is_alphabetic) && l != "a"),
            "{t}"
        );
    }
    // a guess is answered in the same way whether it is right or not
    let (real, none) = (word(4), "Mumblefoo");
    let a = c.run(&["where", &real]).replace(&real, "*");
    let b = c.run(&["where", none]).replace(none, "*");
    assert_eq!(a, b);
    // what the analyst typed himself is not told by us
    c.out.retain(|o| !o.0.contains(&real));

    // reports: right, wrong, broken, and fitted to the old lines
    let good = "SELECT no \"BILL NO\", dt \"DATE\", upper(party_nm) \"PARTY\", tel \"PHONE\", amt \"AMOUNT\", amt * 2 \"HEAD\" FROM bill JOIN party ON id = party WHERE dead = 0 AND dt BETWEEN :from AND :to";
    let own = head[7].to_string();
    let good = good.replace("HEAD", &own);
    let toml = format!("key = [\"BILL NO\"]\nday = \"DATE\"\n[columns]\n\"BILL NO\" = \"sql\"\nDATE = \"sql\"\nPARTY = \"sql\"\nPHONE = \"sql\"\nAMOUNT = \"sql\"\nNOTE = \"typed\"\nMonth = \"typed\"\n\"{own}\" = \"sql\"\n");
    c.write(&format!("{name}.toml"), &toml);
    let few: Vec<String> = bills
        .1
        .lines()
        .skip(2)
        .take(40)
        .map(|l| format!("'{}'", l.split(',').nth(3).unwrap()))
        .collect();
    for (what, q) in [
        ("good", good.clone()),
        (
            "filter",
            good.replace(
                "dead = 0",
                &format!("dead = 0 AND upper(party_nm) <> '{shown}'"),
            ),
        ),
        (
            "list",
            good.replace(
                "dead = 0",
                &format!("dead = 0 AND upper(party_nm) IN ({})", few.join(", ")),
            ),
        ),
        (
            "lines",
            good.replace("dead = 0", &format!("no <> '{no}' AND dead = 0")),
        ),
        (
            "broken",
            good.replace("dead = 0", &format!("dead = '{shown}' AND nothing = 0")),
        ),
        (
            "broken too",
            good.replace("dead = 0", &format!("upper(party_nm) = '{shown}' AND")),
        ),
        (
            "no name",
            good.replace("tel \"PHONE\"", &format!("upper(party_nm) = '{shown}'")),
        ),
        (
            "cut",
            good.replace("upper(party_nm)", "substr(party_nm, 1, 3)"),
        ),
        ("codes", good.replace("tel \"", "unicode(party_nm) \"")),
        (
            "wrong",
            good.replace(
                "upper(party_nm)",
                "upper(coalesce(nullif(remark, ''), party_nm))",
            ),
        ),
        ("other", good.replace("ON id = party", "ON id = party + 1")),
        ("all", good.replace("dead = 0 AND ", "")),
    ] {
        c.write(&format!("{name}.sql"), &q);
        let t = c.run(&["prove", &name, "--examples", "all"]);
        if what == "good" {
            assert!(t.contains("This report is settled"), "{t}");
        }
        c.run(&["prove"]);
    }
    for v in [
        format!("PARTY = {{ is = \"constant\", value = \"{shown}\" }}"),
        "PARTY = { is = \"running\" }".into(),
        "PARTY = \"first\"".into(),
        "PARTY = guess".into(),
        "PARTI = \"sql\"".into(),
    ] {
        c.write(
            &format!("{name}.toml"),
            &toml.replace("PARTY = \"sql\"", &v),
        );
        c.write(&format!("{name}.sql"), &good);
        c.run(&["prove", &name, "--examples", "all"]);
    }
    c.run(&["where", "--heading", "PARTY", "--report", &name]);
    c.run(&["where", "--heading", &own, "--report", &name]);
    c.run(&["where", "--heading", "NOTHING", "--report", &name]);
    c.run(&["prove", "nothing"]);
    c.run(&["prove", &name, "--out", &at("work/proven.json")]);
    let l = c.leaks();
    assert!(l.is_empty(), "{} leaks, the first:\n{}", l.len(), l[0]);

    // the file for the app has the real names, and stands outside
    c.write(&format!("{name}.toml"), &toml);
    let out = at("proven.json");
    c.run(&["prove", &name, "--out", &out]);
    let f: Vec<model::Finding> = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    let f = f.iter().find(|f| f.region.contains(&person(1))).unwrap();
    let heading = person(3).to_uppercase();
    let q = f.sql.as_ref().unwrap();
    assert!(f.fields.iter().any(|x| x.heading == heading));
    assert!(q.columns.iter().any(|x| x.0 == heading && x.1 == own));
    assert!(f.mistakes.iter().any(|m| m.heading == "PARTY"));

    // opened again with the names shown, and masked again: the definition goes along both ways, and the
    // made-up words stay
    c.write(&format!("{name}.sql"), &good);
    let open = [
        "open",
        "--db",
        &db,
        "--books",
        &books,
        "--work",
        &work,
        "--mask",
        "--no-find",
    ];
    let t = c.run(&[&open[..], &["--show", "party.party_nm"]].concat());
    let real = format!(
        "{}.toml",
        format!("bills-{}", person(1))
            .to_lowercase()
            .replace(' ', "-")
    );
    assert!(t.contains("were kept"), "{t}");
    let now = c.files();
    let toml = &now
        .iter()
        .find(|f| f.0 == format!("reports/{real}"))
        .unwrap()
        .1;
    assert!(toml.contains(&format!("\"{heading}\" = \"sql\"")), "{toml}");
    let t = c.run(&["prove", real.trim_end_matches(".toml")]);
    assert!(t.contains("This report is settled"), "{t}");
    c.run(&open);
    c.out.clear();
    let t = c.run(&["prove", &name]);
    assert!(t.contains("This report is settled"), "{t}");
    c.run(&["prove", &name, "--out", &out]);
    let f: Vec<model::Finding> = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    assert_eq!(
        f.iter().filter(|f| f.region.contains(&person(1))).count(),
        1
    );
    let l = c.leaks();
    assert!(l.is_empty(), "{} leaks, the first:\n{}", l.len(), l[0]);

    // the database is gone: its place is not told
    std::fs::rename(c.dir.join("a.db"), c.dir.join("b.db")).unwrap();
    c.out.clear();
    let t = c.run(&["ask", "SELECT 1"]) + &c.run(&["prove"]);
    assert!(!t.contains("a.db") && !t.contains("DIR"), "{t}");
}
