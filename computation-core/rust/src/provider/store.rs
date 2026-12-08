use crate::provider::{now_ms, UsageMetrics};
use g2a_origin::jcs;
use rusqlite::{params, Connection};
use serde_json::json;
use std::path::Path;
use std::sync::Mutex;

pub struct ProviderStore {
    conn: Mutex<Connection>,
}

impl ProviderStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|e| format!("open_db_failed: {e}"))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS provider_memories (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 namespace TEXT NOT NULL,
                 tenant_id TEXT NOT NULL,
                 player_id TEXT NOT NULL,
                 slot_id TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 content TEXT NOT NULL,
                 created_ms INTEGER NOT NULL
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
        Ok(Self {
            conn: Mutex::new(conn),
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
        let trimmed = content.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let clipped: String = trimmed.chars().take(512).collect();
        let guard = self.conn.lock().map_err(|_| "db_poisoned".to_string())?;
        guard
            .execute(
                "INSERT INTO provider_memories (namespace, tenant_id, player_id, slot_id, kind, content, created_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    namespace,
                    tenant_id,
                    player_id,
                    slot_id,
                    kind,
                    clipped,
                    now_ms() as i64
                ],
            )
            .map_err(|e| format!("insert_memory_failed: {e}"))?;
        let _ = guard.execute(
            "DELETE FROM provider_memories
             WHERE namespace = ?1
               AND id NOT IN (
                   SELECT id FROM provider_memories WHERE namespace = ?1 ORDER BY id DESC LIMIT 32
               )",
            params![namespace],
        );
        Ok(())
    }

    pub fn recall_recent(&self, namespace: &str, limit: usize) -> Vec<String> {
        let Ok(guard) = self.conn.lock() else {
            return Vec::new();
        };
        let Ok(mut stmt) = guard.prepare(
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

    pub fn record_usage(&self, tenant_id: &str, usage: &UsageMetrics) {
        if usage.billable_calls == 0 && usage.total_tokens == 0 {
            return;
        }
        let Ok(guard) = self.conn.lock() else {
            return;
        };
        let _ = guard.execute(
            "INSERT INTO tenant_usage (tenant_id, requests_count, prompt_tokens, completion_tokens, total_tokens, updated_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(tenant_id) DO UPDATE SET
                 requests_count = requests_count + excluded.requests_count,
                 prompt_tokens = prompt_tokens + excluded.prompt_tokens,
                 completion_tokens = completion_tokens + excluded.completion_tokens,
                 total_tokens = total_tokens + excluded.total_tokens,
                 updated_ms = excluded.updated_ms",
            params![
                tenant_id,
                usage.billable_calls as i64,
                usage.prompt_tokens as i64,
                usage.completion_tokens as i64,
                usage.total_tokens as i64,
                now_ms() as i64,
            ],
        );
    }

    pub fn save_setting(&self, key: &str, value: &str) {
        let Ok(guard) = self.conn.lock() else {
            return;
        };
        let _ = guard.execute(
            "INSERT INTO provider_settings (key, value, updated_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET
                 value = excluded.value,
                 updated_ms = excluded.updated_ms",
            params![key, value, now_ms() as i64],
        );
    }

    pub fn delete_setting(&self, key: &str) {
        let Ok(guard) = self.conn.lock() else {
            return;
        };
        let _ = guard.execute("DELETE FROM provider_settings WHERE key = ?1", params![key]);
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
