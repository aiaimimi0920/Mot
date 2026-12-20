//! One private checkpoint per (session, invocation generation). No live
//! activity sequence is reserved while another goal can overtake this one.
use super::{Charge, DesktopBilling, ProviderStore, UsageMetrics};
use rusqlite::{params, Connection, OptionalExtension};

// Both ranges are exactly representable by the desktop UI. A generation
// belongs to just one invocation, including after it has been superseded.
pub(super) const RECOVERY: u64 = 1 << 52;

fn recovery_seq(generation: u64) -> Result<u64, String> {
    if !(1..RECOVERY).contains(&generation) {
        return Err("invalid_billing_generation".into());
    }
    Ok(RECOVERY + generation)
}

// Called only at private Provider boot, under the launcher's profile lock,
// before sessions can be created. Preserve stored rates and account identity.
pub(super) fn recover(conn: &mut Connection, scope: &DesktopBilling) -> Result<(), String> {
    let tx = conn
        .transaction()
        .map_err(|_| "billing_transaction_failed")?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS desktop_actions_v1 (
         owner TEXT NOT NULL, session TEXT NOT NULL, seq INTEGER NOT NULL, receipt TEXT NOT NULL,
         PRIMARY KEY(session, seq));",
    )
    .map_err(|_| "billing_progress_init_failed")?;
    let copied = tx
        .execute(
            "INSERT INTO desktop_usage_v1(owner, session, seq, receipt)
         SELECT owner, session, seq, receipt FROM desktop_actions_v1
         WHERE owner=?1 AND seq>?2 AND seq<?3 ORDER BY session, seq",
            params![scope.owner, RECOVERY, 2 * RECOVERY],
        )
        .map_err(|_| "billing_recovery_failed")?;
    let removed = tx
        .execute(
            "DELETE FROM desktop_actions_v1 WHERE owner=?1",
            [&scope.owner],
        )
        .map_err(|_| "billing_recovery_failed")?;
    if copied != removed {
        return Err("billing_recovery_mismatch".into());
    }
    tx.commit().map_err(|_| "billing_commit_failed".into())
}

impl ProviderStore {
    pub(in crate::provider) fn checkpoint_actions(
        &self,
        user: &str,
        session: &str,
        slot: &str,
        generation: u64,
        usage: &UsageMetrics,
    ) -> Result<(), String> {
        if usage.billable_calls == 0 {
            return Err("empty_action_usage".into());
        }
        let item = self.charge(user, session, slot, recovery_seq(generation)?, usage)?;
        write(self, generation, &item, false)
    }
}

// Replace the previous snapshot OR turn it into a live receipt, never both.
// A failure of either statement leaves the preceding verified snapshot intact.
pub(super) fn write(
    store: &ProviderStore,
    generation: u64,
    item: &Charge,
    unused: bool,
) -> Result<(), String> {
    let seq = recovery_seq(generation)?;
    let mut conn = store.conn.lock().map_err(|_| "billing_store_poisoned")?;
    let tx = conn
        .transaction()
        .map_err(|_| "billing_transaction_failed")?;
    let key = params![item.session_id, seq];
    let prior: Option<String> = tx
        .query_row(
            "SELECT receipt FROM desktop_actions_v1 WHERE session=?1 AND seq=?2",
            key,
            |r| r.get(0),
        )
        .optional()
        .map_err(|_| "billing_progress_read_failed")?;
    if let Some(raw) = prior {
        let old: Charge = serde_json::from_str(&raw).map_err(|_| "invalid_billing_progress")?;
        if old.activity_seq != seq
            || old.session_id != item.session_id
            || old.slot_id != item.slot_id
            || old.user_id != item.user_id
            || old.provider_id != item.provider_id
            || old.base != item.base
            || old.per_thousand != item.per_thousand
            || old.billable_calls == 0
            || old.billable_calls > item.billable_calls
            || old.total_tokens > item.total_tokens
            || old.prompt_tokens > item.prompt_tokens
            || old.completion_tokens > item.completion_tokens
        {
            return Err("billing_progress_mismatch".into());
        }
        if tx
            .execute(
                "DELETE FROM desktop_actions_v1 WHERE session=?1 AND seq=?2 AND owner=?3",
                params![item.session_id, seq, item.user_id],
            )
            .map_err(|_| "billing_progress_delete_failed")?
            != 1
        {
            return Err("billing_progress_missing".into());
        }
    }
    if !unused {
        let raw = serde_json::to_string(item).map_err(|_| "billing_encoding_failed")?;
        let sql = if item.activity_seq == seq {
            "INSERT INTO desktop_actions_v1(owner,session,seq,receipt) VALUES(?1,?2,?3,?4)"
        } else {
            "INSERT INTO desktop_usage_v1(owner,session,seq,receipt) VALUES(?1,?2,?3,?4)"
        };
        if tx
            .execute(
                sql,
                params![item.user_id, item.session_id, item.activity_seq, raw],
            )
            .map_err(|e| format!("billing_write_failed: {e}"))?
            != 1
        {
            return Err("billing_write_missing".into());
        }
    }
    tx.commit().map_err(|_| "billing_commit_failed".into())
}
