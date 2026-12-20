use crate::provider::{now_ms, UsageMetrics};
use g2a_origin::jcs;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;

mod memory_retention;
mod settlement;
pub(super) use settlement::DesktopBilling;

pub(super) const MEMORY_HISTORY_LIMIT: usize = 384;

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
        let Ok(mut stmt) = guard.prepare_cached(
            "SELECT content, epoch, timeline_tag, id, kind FROM provider_memories
             WHERE namespace = ?1
             ORDER BY id DESC LIMIT ?2",
        ) else {
            return Vec::new();
        };
        // Scan the bounded history, not just `limit` raw rows: a disallowed
        // timeline or an already-injected outcome must not consume a slot.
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
                with_timeline(content, tag)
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

fn scan_plain_str(b: &[u8], start: usize) -> Option<(&[u8], usize)> {
    if b.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    while i < b.len() {
        if b[i] == b'"' {
            return Some((&b[start + 1..i], i + 1));
        }
        i += 1;
    }
    None
}

fn scan_canonical_json(b: &[u8], start: usize, depth: usize) -> Option<usize> {
    if depth > 16 || start >= b.len() {
        return None;
    }
    match b[start] {
        b'{' => {
            if b.get(start + 1) == Some(&b'}') {
                return (depth > 0).then_some(start + 2);
            }
            let mut pos = start + 1;
            let mut prev_key: Option<&[u8]> = None;
            loop {
                let (key, after_key) = scan_plain_str(b, pos)?;
                if prev_key.is_some_and(|prev| prev >= key) {
                    return None;
                }
                if depth == 0 && key >= b"timeline".as_slice() {
                    return None;
                }
                prev_key = Some(key);
                if b.get(after_key) != Some(&b':') {
                    return None;
                }
                pos = scan_canonical_json(b, after_key + 1, depth + 1)?;
                match b.get(pos)? {
                    b',' => {
                        pos += 1;
                        if b.get(pos) != Some(&b'"') {
                            return None;
                        }
                    }
                    b'}' => return Some(pos + 1),
                    _ => return None,
                }
            }
        }
        b'[' => {
            if b.get(start + 1) == Some(&b']') {
                return Some(start + 2);
            }
            let mut pos = start + 1;
            loop {
                pos = scan_canonical_json(b, pos, depth + 1)?;
                match b.get(pos)? {
                    b',' => {
                        pos += 1;
                        if b.get(pos) == Some(&b']') {
                            return None;
                        }
                    }
                    b']' => return Some(pos + 1),
                    _ => return None,
                }
            }
        }
        b'"' => scan_plain_str(b, start).map(|(_, next)| next),
        b't' => b[start..].starts_with(b"true").then_some(start + 4),
        b'f' => b[start..].starts_with(b"false").then_some(start + 5),
        b'n' => b[start..].starts_with(b"null").then_some(start + 4),
        b'-' | b'0'..=b'9' => {
            let mut pos = start;
            let neg = b[pos] == b'-';
            if neg {
                pos += 1;
            }
            let first = *b.get(pos)?;
            if first == b'0' {
                if neg {
                    return None;
                }
                pos += 1;
            } else if first.is_ascii_digit() {
                let digit_start = pos;
                while pos < b.len() && b[pos].is_ascii_digit() {
                    pos += 1;
                }
                if pos - digit_start > 18 {
                    return None;
                }
            } else {
                return None;
            }
            if b.get(pos)
                .is_some_and(|c| c.is_ascii_digit() || matches!(*c, b'.' | b'e' | b'E'))
            {
                return None;
            }
            Some(pos)
        }
        _ => None,
    }
}

fn can_append_timeline_in_place(b: &[u8]) -> bool {
    b.len() >= 4
        && b[0] == b'{'
        && b[b.len() - 1] == b'}'
        && !b.iter().any(|&c| c < 0x20 || c == b'\\')
        && scan_canonical_json(b, 0, 0) == Some(b.len())
}

fn with_timeline(content: &str, tag: &str) -> String {
    if tag.is_empty() {
        return content.to_owned();
    }
    if !content.trim_start().starts_with('{') {
        #[derive(serde::Serialize)]
        struct TextNote<'a> {
            text: &'a str,
            timeline: &'a str,
        }
        return serde_json::to_string(&TextNote {
            text: content,
            timeline: tag,
        })
        .expect("serializable text note");
    }
    let bytes = content.as_bytes();
    if can_append_timeline_in_place(bytes) {
        let mut out = Vec::with_capacity(bytes.len() + tag.len() + 16);
        out.extend_from_slice(&bytes[..bytes.len() - 1]);
        out.extend_from_slice(br#","timeline":"#);
        serde_json::to_writer(&mut out, tag).expect("serializable timeline tag");
        out.push(b'}');
        return String::from_utf8(out).expect("valid UTF-8 timeline JSON");
    }
    let mut observation = match serde_json::from_str::<Value>(content) {
        Ok(value @ Value::Object(_)) => value,
        _ => json!({"text": content}),
    };
    observation["timeline"] = json!(tag);
    observation.to_string()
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
mod tests {
    use super::*;

    #[test]
    fn cached_statements_preserve_usage_and_recall_contracts() {
        let store = ProviderStore::open(":memory:").unwrap();
        let last = MEMORY_HISTORY_LIMIT + 3;
        for i in 0..=last {
            let (epoch, tag) = if i == last - 1 {
                (2, "shared")
            } else {
                (1, "")
            };
            store
                .append_memory_for_epoch_and_timeline(
                    "ns",
                    "tenant",
                    "user",
                    "slot",
                    epoch,
                    tag,
                    "seen",
                    &format!("entry-{i}"),
                )
                .unwrap();
        }
        let recent = store.recall_recent("ns", last + 1);
        assert_eq!(recent.len(), MEMORY_HISTORY_LIMIT);
        assert_eq!(recent.first().unwrap(), "entry-4");
        assert_eq!(
            store.recall_for_epoch("ns", 1, 2),
            [format!("entry-{}", last - 2), format!("entry-{last}")]
        );
        assert_eq!(
            store.recall_for_epoch_and_timelines("ns", 1, &["shared".into()], 2),
            [
                format!(r#"{{"text":"entry-{}","timeline":"shared"}}"#, last - 1),
                format!("entry-{last}")
            ],
        );
        assert!(store.recall_recent("other", 2).is_empty());

        let usage = UsageMetrics {
            billable_calls: 1,
            prompt_tokens: 60,
            completion_tokens: 40,
            total_tokens: 100,
            ..Default::default()
        };
        store.record_usage("tenant", &usage);
        store.record_usage("other", &usage);
        store.record_usage("tenant", &usage);
        store.record_usage("tenant", &UsageMetrics::default());
        assert_eq!(store.tenant_usage_totals("tenant"), (2, 120, 80, 200));
        let conn = store.conn.lock().unwrap();
        for (pragma, expected) in [
            ("temp_store", 2),
            ("busy_timeout", 5000),
            ("synchronous", 1),
        ] {
            let actual: i64 = conn.pragma_query_value(None, pragma, |r| r.get(0)).unwrap();
            assert_eq!(actual, expected, "{pragma}");
        }
    }

    #[test]
    fn tagged_epoch_zero_memories_require_the_allowed_timeline() {
        let store = ProviderStore::open(":memory:").unwrap();
        store
            .append_memory("ns", "tenant", "user", "slot", "seen", "legacy")
            .unwrap();
        store
            .append_memory_for_epoch_and_timeline(
                "ns",
                "tenant",
                "user",
                "slot",
                0,
                "side-route",
                "passive",
                "hidden clue",
            )
            .unwrap();
        assert_eq!(store.recall_for_epoch("ns", 0, 8), ["legacy"]);
        assert_eq!(store.recall_for_epoch("ns", 7, 8), ["legacy"]);
        assert_eq!(
            store.recall_for_epoch_and_timelines("ns", 7, &["main-route".into()], 8),
            ["legacy"]
        );
        let allowed = store.recall_for_epoch_and_timelines("ns", 7, &["side-route".into()], 8);
        assert_eq!(allowed.len(), 2);
        assert!(allowed[1].contains("hidden clue"));
    }

    #[test]
    fn with_timeline_fast_path_matches_serde_value_across_edge_cases() {
        let ref_with_timeline = |content: &str, tag: &str| -> String {
            if tag.is_empty() {
                return content.to_owned();
            }
            let mut observation = match serde_json::from_str::<Value>(content) {
                Ok(value @ Value::Object(_)) => value,
                _ => json!({"text": content}),
            };
            observation["timeline"] = json!(tag);
            observation.to_string()
        };
        let cases = [
            r#"{"rev":12,"seen":{"gate":"琥珀舱门","status":"locked"}}"#,
            r#"{"entity_refresh":true,"rev":7,"seen":{"items":[1,2,true,false,null,-5,0]}}"#,
            r#"{"rev":1,"seen":{"note":"a\"b\\c\nd"}}"#,
            r#"{"rev":1,"timeline":"old"}"#,
            r#"{"rev":1,"z_last":9}"#,
            r#"{"b":1,"a":2}"#,
            r#"{"a":1,"a":2}"#,
            r#"{"a":-0,"b":1.50}"#,
            r#"{ "rev": 1 }"#,
            r#"{}"#,
            r#"[1,2,3]"#,
            "plain text clue",
        ];
        assert!(can_append_timeline_in_place(cases[0].as_bytes()));
        assert!(can_append_timeline_in_place(cases[1].as_bytes()));
        assert!(!can_append_timeline_in_place(cases[2].as_bytes()));
        assert!(!can_append_timeline_in_place(cases[3].as_bytes()));
        assert!(!can_append_timeline_in_place(cases[4].as_bytes()));
        for tag in ["", "main", "支线\"A\\B"] {
            for sample in cases {
                assert_eq!(
                    with_timeline(sample, tag),
                    ref_with_timeline(sample, tag),
                    "sample={sample} tag={tag}"
                );
            }
        }
    }

    #[test]
    #[ignore = "manual paired release benchmark"]
    fn perf_module_one_sqlite() {
        let store = ProviderStore::open(":memory:").unwrap();
        for i in 0..96 {
            store
                .append_memory_for_epoch_and_timeline(
                    "ns",
                    "tenant",
                    "user",
                    "slot",
                    i % 4,
                    "public",
                    "seen",
                    "observation sample",
                )
                .unwrap();
        }
        let usage = UsageMetrics {
            billable_calls: 1,
            prompt_tokens: 60,
            completion_tokens: 40,
            total_tokens: 100,
            ..Default::default()
        };
        let allowed = vec!["active".to_owned()];
        assert_eq!(
            store
                .recall_for_epoch_and_timelines("ns", 1, &allowed, 12)
                .len(),
            12
        );
        crate::provider::perf::measure("sqlite-usage-and-recall", 3000, || {
            store.record_usage("tenant", &usage);
            std::hint::black_box(store.recall_for_epoch_and_timelines("ns", 1, &allowed, 12));
        });
    }
}
