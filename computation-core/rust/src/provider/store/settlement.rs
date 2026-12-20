//! Private desktop outbox. Only a final activity or an interrupted turn's
//! verified actions can fund a charge. Never infer one from tenant totals.
use super::ProviderStore;
use crate::provider::{ProviderConfig, UsageMetrics};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const PAGE: usize = 64;

mod progress;
use progress::RECOVERY;

pub(in crate::provider) struct DesktopBilling {
    pub(in crate::provider) owner: String,
    provider_id: String,
    base: i64,
    per_thousand: i64,
}

// Never include an utterance, prompt, reply, endpoint or credential here.
#[derive(Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
struct Charge {
    user_id: String,
    provider_id: String,
    slot_id: String,
    session_id: String,
    activity_seq: u64,
    prompt_tokens: u64,
    completion_tokens: u64,
    total_tokens: u64,
    billable_calls: u64,
    base: i64,
    per_thousand: i64,
}

impl ProviderStore {
    pub(in crate::provider) fn enable_billing(
        &mut self,
        config: &ProviderConfig,
        owner: String,
    ) -> Result<(), String> {
        if owner.trim().is_empty()
            || owner.len() > 128
            || config.provider_id != "mot-local"
            || config.listen_addr != "127.0.0.1:0"
            || config.api_key.len() != 64
            || !config.api_key.bytes().all(|b| b.is_ascii_hexdigit())
            || config.pricing.base_credits_per_call < 0
            || config.pricing.credits_per_1k_tokens < 0
        {
            return Err("invalid_desktop_billing_scope".into());
        }
        let conn = self.conn.get_mut().map_err(|_| "billing_store_poisoned")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS desktop_usage_v1 (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                owner TEXT NOT NULL, session TEXT NOT NULL, seq INTEGER NOT NULL,
                receipt TEXT NOT NULL, UNIQUE(session, seq));
                CREATE INDEX IF NOT EXISTS desktop_usage_owner ON desktop_usage_v1(owner, id);",
        )
        .map_err(|e| format!("billing_init_failed: {e}"))?;
        let scope = DesktopBilling {
            owner,
            provider_id: config.provider_id.clone(),
            base: config.pricing.base_credits_per_call,
            per_thousand: config.pricing.credits_per_1k_tokens,
        };
        progress::recover(conn, &scope)?;
        self.billing = Some(scope);
        Ok(())
    }

    fn charge(
        &self,
        user: &str,
        session: &str,
        slot: &str,
        seq: u64,
        usage: &UsageMetrics,
    ) -> Result<Charge, String> {
        let scope = self.billing.as_ref().ok_or("billing_disabled")?;
        if scope.owner != user
            || session.is_empty()
            || slot.is_empty()
            || seq == 0
            || usage.prompt_tokens > usage.total_tokens
            || usage.completion_tokens > usage.total_tokens
            || usage.total_tokens > i64::MAX as u64
            || usage.billable_calls > i64::MAX as u64
        {
            return Err("invalid_desktop_charge".into());
        }
        Ok(Charge {
            user_id: user.into(),
            provider_id: scope.provider_id.clone(),
            session_id: session.into(),
            slot_id: slot.into(),
            activity_seq: seq,
            prompt_tokens: usage.prompt_tokens,
            completion_tokens: usage.completion_tokens,
            total_tokens: usage.total_tokens,
            billable_calls: usage.billable_calls,
            base: scope.base,
            per_thousand: scope.per_thousand,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::provider) fn stage_charge(
        &self,
        user: &str,
        session: &str,
        slot: &str,
        generation: u64,
        seq: u64,
        status: &str,
        usage: &UsageMetrics,
    ) -> Result<(), String> {
        if self.billing.is_none() {
            return Ok(());
        }
        if seq >= RECOVERY {
            return Err("invalid_live_billing_sequence".into());
        }
        let item = self.charge(user, session, slot, seq, usage)?;
        let unused = status == "superseded" && usage.billable_calls == 0 && usage.total_tokens == 0;
        progress::write(self, generation, &item, unused)
    }

    fn pending(&self, scope: &DesktopBilling) -> Result<Vec<Charge>, String> {
        let conn = self.conn.lock().map_err(|_| "billing_store_poisoned")?;
        let mut stmt = conn
            .prepare(
                "SELECT session,seq,receipt FROM desktop_usage_v1
            WHERE owner=?1 ORDER BY id LIMIT ?2",
            )
            .map_err(|_| "billing_query_failed")?;
        let mut rows = stmt
            .query(params![scope.owner, PAGE])
            .map_err(|_| "billing_query_failed")?;
        let mut result = Vec::new();
        while let Some(row) = rows.next().map_err(|_| "billing_read_failed")? {
            let raw: String = row.get(2).map_err(|_| "invalid_billing_record")?;
            let item: Charge = serde_json::from_str(&raw).map_err(|_| "invalid_billing_record")?;
            if item.activity_seq >= 2 * RECOVERY
                || (item.activity_seq >= RECOVERY && item.billable_calls == 0)
                || item.user_id != scope.owner
                || item.provider_id != scope.provider_id
                || item.session_id != row.get::<_, String>(0).map_err(|_| "invalid_session")?
                || item.activity_seq != row.get::<_, u64>(1).map_err(|_| "invalid_sequence")?
            {
                return Err("wrong_billing_identity".into());
            }
            result.push(item);
        }
        Ok(result)
    }

    fn acknowledge(&self, scope: &DesktopBilling, items: &[Charge]) -> Result<(), String> {
        if items.is_empty() || items.len() > PAGE {
            return Err("invalid_billing_batch".into());
        }
        let mut conn = self.conn.lock().map_err(|_| "billing_store_poisoned")?;
        let tx = conn
            .transaction()
            .map_err(|_| "billing_transaction_failed")?;
        for item in items {
            let raw = serde_json::to_string(item).map_err(|_| "billing_encoding_failed")?;
            if item.user_id != scope.owner || item.provider_id != scope.provider_id ||
                tx.execute("DELETE FROM desktop_usage_v1 WHERE owner=?1 AND session=?2 AND seq=?3 AND receipt=?4",
                    params![scope.owner, item.session_id, item.activity_seq, raw])
                    .map_err(|_| "billing_delete_failed")? != 1 {
                return Err("billing_receipt_mismatch".into());
            }
        }
        tx.commit().map_err(|_| "billing_commit_failed".into())
    }

    // The HTTP dispatcher has already verified this run's private Bearer.
    pub(in crate::provider) fn billing_response(&self, method: &str, body: &[u8]) -> (u16, Value) {
        let Some(scope) = &self.billing else {
            return (404, json!({"ok":false}));
        };
        match method {
            "GET" if body.is_empty() => match self.pending(scope) {
                Ok(items) => (
                    200,
                    json!({"ok":true, "owner":scope.owner, "charges":items}),
                ),
                Err(_) => (500, json!({"ok":false,"error":"billing_read_failed"})),
            },
            "POST" if body.len() <= 1 << 20 => {
                let Ok(items) = serde_json::from_slice::<Vec<Charge>>(body) else {
                    return (400, json!({"ok":false}));
                };
                match self.acknowledge(scope, &items) {
                    Ok(()) => (200, json!({"ok":true, "acknowledged":items.len()})),
                    Err(_) => (409, json!({"ok":false,"error":"billing_ack_failed"})),
                }
            }
            _ => (400, json!({"ok":false})),
        }
    }
}

#[cfg(test)]
mod tests;
