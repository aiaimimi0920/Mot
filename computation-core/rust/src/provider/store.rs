use crate::provider::{now_ms, UsageMetrics};
use g2a_origin::jcs;
use rusqlite::{params, Connection};
use serde_json::json;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;

mod memory_retention;
mod settlement;
mod timeline;
pub(super) use settlement::DesktopBilling;

pub(super) const MEMORY_HISTORY_LIMIT: usize = 384;
const HISTORY_WINDOW: &str = "SELECT content, epoch, timeline_tag, id, kind FROM provider_memories
             WHERE namespace = ?1 ORDER BY id DESC LIMIT ?2";

pub struct ProviderStore {
    conn: Mutex<Connection>,
    pub(super) billing: Option<DesktopBilling>,
}

impl ProviderStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|e| format!("open_db_failed: {e}"))?;
        conn.execute_batch(
            "PRAGMA busy_timeout = 5000;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             CREATE TABLE IF NOT EXISTS provider_memories (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 namespace TEXT NOT NULL,
                 tenant_id TEXT NOT NULL,
                 player_id TEXT NOT NULL,
                 slot_id TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 content TEXT NOT NULL,
                 created_ms INTEGER NOT NULL,
                 epoch INTEGER NOT NULL DEFAULT 0,
                 timeline_tag TEXT NOT NULL DEFAULT ''
             );
             CREATE INDEX IF NOT EXISTS idx_provider_memories_ns
                 ON provider_memories(namespace, id DESC);
             CREATE TABLE IF NOT EXISTS tenant_usage (
                 tenant_id TEXT PRIMARY KEY,
                 requests_count INTEGER NOT NULL DEFAULT 0,
                 prompt_tokens INTEGER NOT NULL DEFAULT 0,
                 completion_tokens INTEGER NOT NULL DEFAULT 0,
                 total_tokens INTEGER NOT NULL DEFAULT 0,
                 updated_ms INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS provider_settings (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL,
                 updated_ms INTEGER NOT NULL DEFAULT 0
             );",
        )
        .map_err(|e| format!("init_db_failed: {e}"))?;
        let _ = conn.execute(
            "ALTER TABLE provider_memories ADD COLUMN epoch INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE provider_memories ADD COLUMN timeline_tag TEXT NOT NULL DEFAULT ''",
            [],
        );
        Ok(Self {
            conn: Mutex::new(conn),
            billing: None,
        })
    }

    pub fn compute_namespace(
        tenant_id: &str,
        player_id: &str,
        game_instance_id: &str,
        slot_id: &str,
    ) -> String {
        let raw = json!([tenant_id, player_id, game_instance_id, slot_id]).to_string();
        jcs::parse_strict_json(&raw)
            .ok()
            .and_then(|v| jcs::digest_sha256("mot.provider.memory.v1", &v).ok())
            .unwrap_or_else(|| format!("{tenant_id}:{player_id}:{game_instance_id}:{slot_id}"))
    }

    pub fn append_memory(
        &self,
        namespace: &str,
        tenant_id: &str,
        player_id: &str,
        slot_id: &str,
        kind: &str,
        content: &str,
    ) -> Result<(), String> {
        self.append_memory_for_epoch(namespace, tenant_id, player_id, slot_id, 0, kind, content)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn append_memory_for_epoch(
        &self,
        namespace: &str,
        tenant_id: &str,
        player_id: &str,
        slot_id: &str,
        epoch: u64,
        kind: &str,
        content: &str,
    ) -> Result<(), String> {
        self.append_memory_for_epoch_and_timeline(
            namespace, tenant_id, player_id, slot_id, epoch, "", kind, content,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn append_memory_for_epoch_and_timeline(
        &self,
        namespace: &str,
        tenant_id: &str,
        player_id: &str,
        slot_id: &str,
        epoch: u64,
        timeline_tag: &str,
        kind: &str,
        content: &str,
    ) -> Result<(), String> {
        self.append_memory_with_id(
            namespace,
            tenant_id,
            player_id,
            slot_id,
            epoch,
            timeline_tag,
            kind,
            content,
        )
        .map(|_| ())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn append_memory_with_id(
        &self,
        namespace: &str,
        tenant_id: &str,
        player_id: &str,
        slot_id: &str,
        epoch: u64,
        timeline_tag: &str,
        kind: &str,
        content: &str,
    ) -> Result<Option<i64>, String> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        // A bounded passive observation also carries its timeline in the JSON.
        let max_chars = if matches!(kind, "passive" | "entity_refresh") {
            1536
        } else {
            512
        };
        let clipped: String = trimmed.chars().take(max_chars).collect();
        let clean_tag: String = timeline_tag.trim().chars().take(128).collect();
        let mut guard = self.conn.lock().map_err(|_| "db_poisoned".to_string())?;
        let tx = guard
            .transaction()
            .map_err(|e| format!("memory_write_begin_failed: {e}"))?;
        tx
            .prepare_cached(
                "INSERT INTO provider_memories (namespace, tenant_id, player_id, slot_id, kind, content, created_ms, epoch, timeline_tag)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )
            .and_then(|mut stmt| stmt.execute(params![
                    namespace,
                    tenant_id,
                    player_id,
                    slot_id,
                    kind,
                    clipped,
                    now_ms() as i64,
                    epoch as i64,
                    clean_tag
            ]))
            .map_err(|e| format!("insert_memory_failed: {e}"))?;
        let id = tx.last_insert_rowid();
        if id > MEMORY_HISTORY_LIMIT as i64 {
            memory_retention::prune(&tx, namespace)
                .map_err(|e| format!("memory_prune_failed: {e}"))?;
        }
        tx.commit()
            .map_err(|e| format!("memory_write_commit_failed: {e}"))?;
        Ok(Some(id))
    }

    pub fn recall_recent(&self, namespace: &str, limit: usize) -> Vec<String> {
        let Ok(guard) = self.conn.lock() else {
            return Vec::new();
        };
        let Ok(mut stmt) = guard.prepare_cached(
            "SELECT content FROM provider_memories WHERE namespace = ?1 ORDER BY id DESC LIMIT ?2",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![namespace, limit as i64], |r| r.get::<_, String>(0))
        else {
            return Vec::new();
        };
        let mut out: Vec<String> = rows.flatten().collect();
        out.reverse();
        out
    }

    pub fn recall_for_epoch(
        &self,
        namespace: &str,
        current_epoch: u64,
        limit: usize,
    ) -> Vec<String> {
        self.recall_for_epoch_and_timelines(namespace, current_epoch, &[], limit)
    }

    /// G2A V0.0.1 §7.2 & §8.1 SpoilerGuard + `allowed_timeline_tags` Recall:
    /// Recalls memories from `current_epoch` PLUS any persistent world memories matching an active
    /// `allowed_timeline_tags` entry negotiated via `org.g2a.narrative.timeline.v1`.
    pub fn recall_for_epoch_and_timelines(
        &self,
        namespace: &str,
        current_epoch: u64,
        allowed_timelines: &[String],
        limit: usize,
    ) -> Vec<String> {
        self.recall_excluding_outcomes(namespace, current_epoch, allowed_timelines, limit, None)
    }

    // Unlike general recall, an epoch pair cannot be taken from a previous
    // visit, a tag-rewritten record or a best-effort partial query. The caller
    // also checks the raw envelopes and the live session's observation count.
    pub(super) fn epoch_sightings(
        &self,
        namespace: &str,
        epoch: u64,
        tag: &str,
        max_sightings: usize,
    ) -> Option<Vec<String>> {
        let guard = self.conn.lock().ok()?;
        let mut stmt = guard.prepare_cached(HISTORY_WINDOW).ok()?;
        let mut rows = stmt
            .query(params![namespace, MEMORY_HISTORY_LIMIT as i64])
            .ok()?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().ok()? {
            if row.get::<_, i64>(1).ok()? as u64 != epoch {
                continue;
            }
            match row.get_ref(4).ok()?.as_str().ok()? {
                "outcome" | "episodic" => continue,
                "passive" if row.get_ref(2).ok()?.as_str().ok()? == tag => {
                    out.push(row.get::<_, String>(0).ok()?);
                    // Count only actual sightings. Notes and older epochs
                    // cannot displace a sighting within the bounded scan.
                    if out.len() == max_sightings {
                        break;
                    }
                }
                _ => return None,
            }
        }
        out.reverse();
        Some(out)
    }

    pub(super) fn recall_excluding_outcomes(
        &self,
        namespace: &str,
        current_epoch: u64,
        allowed_timelines: &[String],
        limit: usize,
        excluded: Option<&HashSet<i64>>,
    ) -> Vec<String> {
        if limit == 0 {
            return Vec::new();
        }
        let excluded = excluded.filter(|ids| !ids.is_empty());
        let Ok(guard) = self.conn.lock() else {
            return Vec::new();
        };
        let Ok(mut stmt) = guard.prepare_cached(HISTORY_WINDOW) else {
            return Vec::new();
        };
        // Scan the bounded history, not just `limit` raw rows: a disallowed
        // timeline or an already-injected outcome must not consume a slot.
        let mut tags = timeline::ValidatedTags::default();
        let Ok(rows) = stmt.query_map(params![namespace, MEMORY_HISTORY_LIMIT as i64], |r| {
            let ep = r.get::<_, i64>(1)? as u64;
            let tag = r.get_ref(2)?.as_str()?;
            // Keep legacy untagged epoch-zero notes visible, but do not
            // let a tagged observation escape its timeline just because
            // the source context did not carry an epoch.
            let visible = (ep == 0 && tag.is_empty())
                || (ep != 0 && ep == current_epoch)
                || (!tag.is_empty() && allowed_timelines.iter().any(|t| t == tag));
            if !visible {
                return Ok(None);
            }
            use rusqlite::types::ValueRef::Text;
            let kind = r.get_ref(4)?;
            if matches!(kind, Text(b"outcome"))
                && excluded.is_some_and(|ids| r.get::<_, i64>(3).is_ok_and(|id| ids.contains(&id)))
            {
                return Ok(None);
            }
            let content = r.get_ref(0)?.as_str()?;
            Ok(Some(if matches!(kind, Text(b"episodic")) {
                #[derive(serde::Serialize)]
                struct AssistantNote<'a> {
                    assistant_note: &'a str,
                    #[serde(skip_serializing_if = "str::is_empty")]
                    timeline: &'a str,
                }
                serde_json::to_string(&AssistantNote {
                    assistant_note: content,
                    timeline: tag,
                })
                .expect("serializable assistant note")
            } else if tag.is_empty() {
                content.to_owned()
            } else {
                tags.attach(content, tag)
            }))
        }) else {
            return Vec::new();
        };
        let mut out: Vec<_> = rows.flatten().flatten().take(limit).collect();
        out.reverse();
        out
    }

    pub fn clear_memories_for_slot(&self, slot_id: &str) -> Result<usize, String> {
        let guard = self.conn.lock().map_err(|_| "db_poisoned".to_string())?;
        if slot_id.trim().is_empty() {
            guard
                .execute("DELETE FROM provider_memories", [])
                .map_err(|e| format!("clear_memories_failed: {e}"))
        } else {
            guard
                .execute(
                    "DELETE FROM provider_memories WHERE slot_id = ?1",
                    params![slot_id.trim()],
                )
                .map_err(|e| format!("clear_memories_failed: {e}"))
        }
    }

    pub fn record_usage(&self, tenant_id: &str, usage: &UsageMetrics) {
        if usage.billable_calls == 0 && usage.total_tokens == 0 {
            return;
        }
        let Ok(guard) = self.conn.lock() else {
            return;
        };
        let Ok(mut stmt) = guard.prepare_cached(
            "INSERT INTO tenant_usage (tenant_id, requests_count, prompt_tokens, completion_tokens, total_tokens, updated_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(tenant_id) DO UPDATE SET
                 requests_count = requests_count + excluded.requests_count,
                 prompt_tokens = prompt_tokens + excluded.prompt_tokens,
                 completion_tokens = completion_tokens + excluded.completion_tokens,
                 total_tokens = total_tokens + excluded.total_tokens,
                 updated_ms = excluded.updated_ms",
        ) else {
            return;
        };
        let _ = stmt.execute(params![
            tenant_id,
            usage.billable_calls as i64,
            usage.prompt_tokens as i64,
            usage.completion_tokens as i64,
            usage.total_tokens as i64,
            now_ms() as i64,
        ]);
    }

    #[cfg(test)]
    pub(super) fn tenant_usage_totals(&self, tenant: &str) -> (u64, u64, u64, u64) {
        self.conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT requests_count, prompt_tokens, completion_tokens, total_tokens
             FROM tenant_usage WHERE tenant_id = ?1",
                [tenant],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap()
    }

    pub fn save_setting(&self, key: &str, value: &str) {
        let _ = self.try_save_setting(key, value);
    }

    pub(super) fn try_save_setting(&self, key: &str, value: &str) -> Result<(), String> {
        let guard = self.conn.lock().map_err(|_| "settings_lock_poisoned")?;
        guard
            .execute(
                "INSERT INTO provider_settings (key, value, updated_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET
                 value = excluded.value,
                 updated_ms = excluded.updated_ms",
                params![key, value, now_ms() as i64],
            )
            .map(|_| ())
            .map_err(|e| format!("save_setting_failed: {e}"))
    }

    pub fn delete_setting(&self, key: &str) {
        let _ = self.try_delete_setting(key);
    }

    pub(super) fn try_delete_setting(&self, key: &str) -> Result<(), String> {
        let guard = self.conn.lock().map_err(|_| "settings_lock_poisoned")?;
        guard
            .execute("DELETE FROM provider_settings WHERE key = ?1", params![key])
            .map(|_| ())
            .map_err(|e| format!("delete_setting_failed: {e}"))
    }

    pub fn load_setting(&self, key: &str) -> Option<String> {
        let guard = self.conn.lock().ok()?;
        guard
            .query_row(
                "SELECT value FROM provider_settings WHERE key = ?1",
                params![key],
                |r| r.get::<_, String>(0),
            )
            .ok()
    }
}

// Only used to select prompt guidance; permission checks use the SQLite columns.
pub(super) fn is_assistant_memory_note(record: &str) -> bool {
    record.starts_with(r#"{"assistant_note":"#)
}

#[cfg(test)]
#[test]
fn recall_omits_only_outcomes_persisted_by_the_current_goal() {
    let store = ProviderStore::open(":memory:").unwrap();
    let write = |epoch, kind, content| {
        store
            .append_memory_with_id(
                "ns", "tenant", "player", "slot", epoch, "visible", kind, content,
            )
            .unwrap()
            .unwrap()
    };
    write(2, "outcome", "identical evidence");
    let current = write(2, "outcome", "identical evidence");
    write(2, "passive", "observed change");
    write(1, "episodic", "prior note in the visible timeline");
    assert_eq!(
        store.recall_excluding_outcomes(
            "ns",
            2,
            &["visible".into()],
            24,
            Some(&HashSet::from([current]))
        ),
        [
            r#"{"text":"identical evidence","timeline":"visible"}"#,
            r#"{"text":"observed change","timeline":"visible"}"#,
            r#"{"assistant_note":"prior note in the visible timeline","timeline":"visible"}"#
        ],
    );
}

#[cfg(test)]
mod tests;
