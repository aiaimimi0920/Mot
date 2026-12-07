use crate::Result;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::path::PathBuf;

/// No file (not even an empty DB) until an explicit, validated save.
pub struct Memory(pub PathBuf);
impl Memory {
    fn open(&self, create: bool) -> Result<Option<Connection>> {
        if !create && !self.0.try_exists().map_err(|_| "memory_io")? {
            return Ok(None);
        }
        let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE;
        if create {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        }
        let db = Connection::open_with_flags(&self.0, flags).map_err(|_| "memory_open")?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA secure_delete=ON;")
            .map_err(|_| "memory_setup")?;
        if create {
            db.execute_batch("CREATE TABLE IF NOT EXISTS facts(ns TEXT NOT NULL,k TEXT NOT NULL,v TEXT NOT NULL, PRIMARY KEY(ns,k)) WITHOUT ROWID;").map_err(|_|"memory_setup")?;
        }
        Ok(Some(db))
    }
    fn raw(&self, ns: &str, key: &str) -> Result<Option<String>> {
        let Some(db) = self.open(false)? else {
            return Ok(None);
        };
        let v: Option<String> = db
            .query_row(
                "SELECT v FROM facts WHERE ns=? AND k=?",
                params![ns, key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| "memory_read")?;
        Ok(v)
    }
    pub fn get(&self, ns: &str, key: &str) -> Result<Option<String>> {
        let v = self.raw(ns, key)?;
        if key == "milestone" {
            if let Some((_, _, fact)) = v.as_deref().and_then(reviewed) {
                return Ok(Some(fact.to_owned()));
            }
        }
        if v.as_ref().is_some_and(|v| !allowed(key, v)) {
            return Err("invalid_stored_fact");
        }
        Ok(v)
    }
    pub fn save(&self, ns: &str, key: &str, value: &str, consent: bool) -> Result<()> {
        if !consent {
            return Err("consent_required");
        }
        if !allowed(key, value) {
            return Err("invalid_fact");
        }
        self.write(ns, key, value)
    }
    pub(crate) fn save_review(&self, ns: &str, scene: &str, epoch: u64, fact: &str) -> Result<()> {
        if !crate::learning::valid_scene(scene) || !allowed("milestone", fact) {
            return Err("invalid_fact");
        }
        self.write(ns, "milestone", &format!("{scene}:{epoch}:{fact}"))
    }
    pub(crate) fn recalled(
        &self,
        ns: &str,
        scene: &str,
        epoch: u64,
    ) -> Result<Option<&'static str>> {
        let value = self.raw(ns, "milestone")?;
        Ok(match value.as_deref().and_then(reviewed) {
            Some((s, e, "shared_retry")) if s == scene && e < epoch => {
                Some("上次我们试过这一关，还没过。想再试的话，可以先看看这次有哪些选择。")
            }
            Some((s, e, "shared_win")) if s == scene && e < epoch => {
                Some("我们以前一起过了这一关。如果这次想换个走法，也可以从眼前的选项开始。")
            }
            _ => None,
        })
    }
    fn write(&self, ns: &str, key: &str, value: &str) -> Result<()> {
        self.open(true)?
            .ok_or("memory_open")?
            .execute(
                "INSERT INTO facts VALUES (?,?,?) ON CONFLICT(ns,k) DO UPDATE SET v=excluded.v",
                params![ns, key, value],
            )
            .map_err(|_| "memory_write")?;
        Ok(())
    }
    pub fn forget(&self, ns: &str, key: &str) -> Result<()> {
        if let Some(db) = self.open(false)? {
            db.execute("DELETE FROM facts WHERE ns=? AND k=?", params![ns, key])
                .map_err(|_| "memory_delete")?;
        }
        Ok(())
    }
}
fn reviewed(v: &str) -> Option<(&str, u64, &str)> {
    let (scene, rest) = v.split_once(':')?;
    let (epoch, fact) = rest.split_once(':')?;
    (crate::learning::valid_scene(scene) && allowed("milestone", fact)).then_some((
        scene,
        epoch.parse().ok()?,
        fact,
    ))
}
fn allowed(k: &str, v: &str) -> bool {
    matches!(
        (k, v),
        ("style", "quiet" | "warm")
            | ("milestone", "shared_win" | "shared_retry")
            | ("presence", "timely" | "key_only")
    )
}
