//! People, passwords and sessions. Passwords are kept only as Argon2id hashes, sessions only as hashes
//! of their token, so a copy of the store lets nobody in.
use super::sqlite::{stamp, Sqlite};
use crate::desk::store::StoreError;
use crate::desk::{Actor, Refusal};
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Argon2, PasswordHash};
use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

type Res<T> = Result<T, Refusal>;
/// A session ends after this long without use, and in any case after `LONGEST`.
const IDLE: i64 = 12;
const LONGEST: i64 = 24 * 7;
const TRIES: u32 = 5;
const WAIT_SECONDS: i64 = 60;

#[derive(serde::Serialize)]
pub struct Person {
    pub name: String,
    pub admin: bool,
    pub active: bool,
    pub last: Option<String>,
}
#[derive(Default)]
pub struct Guard {
    failed: HashMap<String, (u32, DateTime<Utc>)>,
}
impl Guard {
    fn blocked(&self, name: &str, now: DateTime<Utc>) -> bool {
        self.failed
            .get(name)
            .is_some_and(|(n, t)| *n >= TRIES && now - *t < Duration::seconds(WAIT_SECONDS))
    }
    fn failed(&mut self, name: &str, now: DateTime<Utc>) {
        if self.failed.len() > 1000 {
            self.failed
                .retain(|_, x| now - x.1 < Duration::seconds(WAIT_SECONDS));
        }
        let x = self.failed.entry(name.into()).or_insert((0, now));
        if now - x.1 >= Duration::seconds(WAIT_SECONDS) {
            x.0 = 0;
        }
        *x = (x.0 + 1, now);
    }
}
fn sql(e: rusqlite::Error) -> Refusal {
    StoreError::from(e).into()
}
pub fn random<const N: usize>() -> Res<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b)
        .map_err(|_| Refusal::Broken("This computer gives no random numbers.".into()))?;
    Ok(b)
}
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
fn hash(password: &str) -> Res<String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|_| Refusal::Broken("The password could not be kept.".into()))
}
fn right(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| {
        Argon2::default()
            .verify_password(password.as_bytes(), &h)
            .is_ok()
    })
}
fn good_password(p: &str, name: &str) -> Res<()> {
    if p.chars().count() < 10 {
        return Err(Refusal::wrong("The password needs at least 10 characters."));
    }
    if p.len() > 500 {
        return Err(Refusal::wrong("The password is too long."));
    }
    let same = p.chars().all(|c| Some(c) == p.chars().next());
    if same || p.eq_ignore_ascii_case(name) {
        return Err(Refusal::wrong("This password is too easy to guess."));
    }
    Ok(())
}
fn good_name(n: &str) -> Res<String> {
    let n = n.trim();
    let ok = !n.is_empty() && n.chars().count() <= 60 && !n.chars().any(char::is_control);
    if ok {
        Ok(n.into())
    } else {
        Err(Refusal::wrong("Type a name of at most 60 characters."))
    }
}

impl Sqlite {
    pub fn nobody_yet(&self) -> Res<bool> {
        let n: i64 = self
            .db
            .query_row("SELECT count(*) FROM people", [], |r| r.get(0))
            .map_err(sql)?;
        Ok(n == 0)
    }
    pub fn people(&self) -> Res<Vec<Person>> {
        let q = "SELECT name, admin, active, last FROM people ORDER BY active DESC, name";
        let mut s = self.db.prepare(q).map_err(sql)?;
        let all = s
            .query_map([], |r| {
                Ok(Person {
                    name: r.get(0)?,
                    admin: r.get(1)?,
                    active: r.get(2)?,
                    last: r.get(3)?,
                })
            })
            .map_err(sql)?;
        all.collect::<Result<_, _>>().map_err(sql)
    }
    pub fn add_person(&self, name: &str, password: &str, admin: bool) -> Res<String> {
        let name = good_name(name)?;
        good_password(password, &name)?;
        let q = "INSERT INTO people(name, hash, admin) VALUES(?, ?, ?) ON CONFLICT DO NOTHING";
        let n = self
            .db
            .execute(q, params![name, hash(password)?, admin])
            .map_err(sql)?;
        if n == 0 {
            return Err(Refusal::Conflict(format!(
                "There is already somebody called {name}."
            )));
        }
        Ok(name)
    }
    /// Somebody must stay able to look after the app.
    pub fn change_person(
        &mut self,
        name: &str,
        admin: Option<bool>,
        active: Option<bool>,
        password: Option<&str>,
    ) -> Res<()> {
        let hashed = match password {
            Some(p) => {
                good_password(p, name)?;
                Some(hash(p)?)
            }
            None => None,
        };
        let tx = self.db.transaction().map_err(sql)?;
        let q = "UPDATE people SET admin = coalesce(?2, admin), active = coalesce(?3, active), hash = coalesce(?4, hash) WHERE name = ?1";
        let n = tx
            .execute(q, params![name, admin, active, hashed])
            .map_err(sql)?;
        if n == 0 {
            return Err(Refusal::NotFound(format!("There is nobody called {name}.")));
        }
        let left: i64 = tx
            .query_row(
                "SELECT count(*) FROM people WHERE admin AND active",
                [],
                |r| r.get(0),
            )
            .map_err(sql)?;
        if left == 0 {
            return Err(Refusal::Conflict(
                "At least one administrator must stay.".into(),
            ));
        }
        // Whatever changed, the old sessions of this person end.
        tx.execute("DELETE FROM sessions WHERE name = ?", [name])
            .map_err(sql)?;
        tx.commit().map_err(sql)
    }
    pub fn check_password(&self, name: &str, password: &str) -> Res<Option<Actor>> {
        let q = "SELECT name, hash, admin FROM people WHERE name = ? AND active";
        let found: Option<(String, String, bool)> = self
            .db
            .query_row(q, [name.trim()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()
            .map_err(sql)?;
        match found {
            Some((name, h, admin)) if right(password, &h) => Ok(Some(Actor { name, admin })),
            Some(_) => Ok(None),
            None => {
                // The same work for a name that does not exist, so the answer takes as long.
                let _ = hash(password);
                Ok(None)
            }
        }
    }
    pub fn sign_in(
        &self,
        guard: &mut Guard,
        name: &str,
        password: &str,
        now: DateTime<Utc>,
    ) -> Res<(Actor, String)> {
        let key = name.trim().to_lowercase();
        if guard.blocked(&key, now) {
            return Err(Refusal::Conflict(
                "Too many wrong passwords. Wait a minute and try again.".into(),
            ));
        }
        match self.check_password(name, password)? {
            None => {
                guard.failed(&key, now);
                Err(Refusal::wrong("The name or the password is not right."))
            }
            Some(who) => {
                guard.failed.remove(&key);
                let token = hex(&random::<32>()?);
                let q = "INSERT INTO sessions(token, name, used, made) VALUES(?, ?, ?, ?)";
                let t = stamp(now);
                self.db
                    .execute(q, params![digest(&token), who.name, t, t])
                    .map_err(sql)?;
                self.db
                    .execute("UPDATE people SET last = ? WHERE name = ?", [&t, &who.name])
                    .map_err(sql)?;
                Ok((who, token))
            }
        }
    }
    pub fn session(&self, token: &str, now: DateTime<Utc>) -> Res<Option<Actor>> {
        let idle = stamp(now - Duration::hours(IDLE));
        let oldest = stamp(now - Duration::hours(LONGEST));
        self.db
            .execute(
                "DELETE FROM sessions WHERE used < ? OR made < ?",
                [idle, oldest],
            )
            .map_err(sql)?;
        let q = "SELECT p.name, p.admin FROM sessions s JOIN people p ON p.name = s.name AND p.active WHERE s.token = ?";
        let who = self
            .db
            .query_row(q, params![digest(token)], |r| {
                Ok(Actor {
                    name: r.get(0)?,
                    admin: r.get(1)?,
                })
            })
            .optional()
            .map_err(sql)?;
        if who.is_some() {
            self.db
                .execute(
                    "UPDATE sessions SET used = ? WHERE token = ?",
                    params![stamp(now), digest(token)],
                )
                .map_err(sql)?;
        }
        Ok(who)
    }
    pub fn sign_out(&self, token: &str) -> Res<()> {
        self.db
            .execute(
                "DELETE FROM sessions WHERE token = ?",
                params![digest(token)],
            )
            .map_err(sql)?;
        Ok(())
    }
}
fn digest(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}
