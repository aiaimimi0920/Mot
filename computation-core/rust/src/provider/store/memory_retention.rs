use rusqlite::{params, Transaction};

const CAPACITY: i64 = super::MEMORY_HISTORY_LIMIT as i64;
const KEEP_RECENT: i64 = 64;

// Keep the newest raw records verbatim. Under pressure, evict older copies of
// the same scoped observation first, then supplemental updates and assistant
// reports, then oldest first.
pub(super) fn prune(tx: &Transaction<'_>, namespace: &str) -> rusqlite::Result<()> {
    let over_capacity = tx
        .prepare_cached(
            "SELECT 1 FROM provider_memories WHERE namespace = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2",
        )?
        .query_row(params![namespace, CAPACITY], |_| Ok(true));
    match over_capacity {
        Ok(true) => {}
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(()),
        Err(e) => return Err(e),
        Ok(false) => return Ok(()),
    }
    let size: i64 = tx
        .prepare_cached("SELECT count(*) FROM provider_memories WHERE namespace = ?1")?
        .query_row([namespace], |row| row.get(0))?;
    if size <= CAPACITY {
        return Ok(());
    }

    tx.prepare_cached(
        "WITH keyed AS (
             SELECT id, epoch, timeline_tag, kind,
                    CASE WHEN kind = 'passive' AND json_valid(content) THEN
                         CASE WHEN json_type(content, '$.rev') = 'integer'
                               AND json_type(content, '$.seen') = 'object'
                              THEN json_remove(content, '$.rev') END
                    END AS passive_key
             FROM provider_memories WHERE namespace = ?1
         ), ordered AS (
             SELECT id, passive_key, kind,
                    row_number() OVER (ORDER BY id DESC) AS recency,
                    row_number() OVER (
                        PARTITION BY epoch, timeline_tag, passive_key ORDER BY id DESC
                    ) AS copy_rank
             FROM keyed
         )
         DELETE FROM provider_memories WHERE id IN (
             SELECT id FROM ordered WHERE recency > ?2
             ORDER BY CASE
                          WHEN passive_key IS NOT NULL AND copy_rank > 1 THEN 0
                          WHEN kind = 'entity_refresh' THEN 1
                          WHEN kind = 'episodic' THEN 2
                          ELSE 3
                      END, id
             LIMIT ?3
         )",
    )?
    .execute(params![namespace, KEEP_RECENT, size - CAPACITY])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::store::ProviderStore;
    use serde_json::json;

    #[test]
    fn memory_retention_preserves_unique_observations_and_outcomes_under_report_flood() {
        let store = ProviderStore::open(":memory:").unwrap();
        let write = |epoch, tag, kind, content: &str| {
            store
                .append_memory_for_epoch_and_timeline(
                    "ns", "tenant", "player", "slot", epoch, tag, kind, content,
                )
                .unwrap();
        };
        let verified = r#"{"rev":3,"seen":{"amount":17}}"#;
        let other_timeline = r#"{"rev":4,"seen":{"amount":93}}"#;
        let outcome = r#"{"m":"receipt","st":"succeeded","eff":{"amount":19}}"#;
        write(1, "authorized", "passive", verified);
        write(1, "other", "passive", other_timeline);
        write(2, "", "outcome", outcome);
        let end = CAPACITY + 24;
        for i in 0..end {
            write(2, "", "episodic", &format!("assistant draft {i}"));
        }
        let recent = store.recall_recent("ns", CAPACITY as usize);
        assert_eq!(recent.len(), CAPACITY as usize);
        assert_eq!(
            recent.last().unwrap(),
            &format!("assistant draft {}", end - 1)
        );
        assert_eq!(
            &recent[recent.len() - KEEP_RECENT as usize..],
            (end - KEEP_RECENT..end)
                .map(|i| format!("assistant draft {i}"))
                .collect::<Vec<_>>(),
        );
        let visible = store.recall_for_epoch_and_timelines(
            "ns",
            2,
            &["authorized".into()],
            CAPACITY as usize,
        );
        assert_eq!(
            visible
                .iter()
                .filter(|row| row.contains(r#""amount":17"#) || row.as_str() == outcome)
                .count(),
            2,
            "model notes displaced the only direct observations"
        );
        assert!(!visible.iter().any(|row| row.contains(r#""amount":93"#)));
    }

    #[test]
    fn memory_retention_rolls_back_the_insert_if_pruning_fails() {
        let store = ProviderStore::open(":memory:").unwrap();
        let write = |content: &str| {
            store.append_memory_for_epoch("ns", "tenant", "player", "slot", 1, "outcome", content)
        };
        for i in 0..CAPACITY {
            write(&format!("outcome {i}")).unwrap();
        }
        let before = store.recall_recent("ns", CAPACITY as usize);
        store
            .conn
            .lock()
            .unwrap()
            .execute_batch(
                "CREATE TEMP TRIGGER fail_prune BEFORE DELETE ON provider_memories
             BEGIN SELECT RAISE(ABORT, 'fixture_prune_failure'); END;",
            )
            .unwrap();
        assert!(write("newest outcome")
            .unwrap_err()
            .starts_with("memory_prune_failed:"));
        assert_eq!(store.recall_recent("ns", CAPACITY as usize), before);
    }

    #[test]
    fn memory_retention_keeps_recent_raw_history_and_different_scoped_facts() {
        let store = ProviderStore::open(":memory:").unwrap();
        let write = |ns, epoch, tag, rev, value| {
            store
                .append_memory_for_epoch_and_timeline(
                    ns,
                    "tenant",
                    "player",
                    "slot",
                    epoch,
                    tag,
                    "passive",
                    &json!({"rev":rev,"seen":{"items":[{"id":"gate","state":value}]}}).to_string(),
                )
                .unwrap();
        };
        write("ns", 1, "hall", 1, "closed");
        write("ns", 1, "courtyard", 1, "locked");
        write("ns", 2, "hall", 1, "open");
        write("ns", 2, "other", 1, "open");
        write("other-ns", 2, "hall", 1, "other player");
        let end = CAPACITY as usize + 54;
        for rev in 2..end as u64 {
            write("ns", 3, "hall", rev, "open");
        }
        let recent = store.recall_recent("ns", end);
        assert_eq!(recent.len(), CAPACITY as usize);
        let revisions: Vec<_> = recent
            .iter()
            .rev()
            .take(KEEP_RECENT as usize)
            .map(|record| {
                serde_json::from_str::<serde_json::Value>(record).unwrap()["rev"]
                    .as_u64()
                    .unwrap()
            })
            .collect();
        assert_eq!(
            revisions,
            (end as u64 - KEEP_RECENT as u64..end as u64)
                .rev()
                .collect::<Vec<_>>()
        );
        let hall =
            store.recall_for_epoch_and_timelines("ns", 4, &["hall".into()], CAPACITY as usize);
        assert!(hall.iter().any(|entry| entry.contains("closed")));
        assert!(hall
            .iter()
            .any(|entry| entry.contains(r#""rev":1"#) && entry.contains("open")));
        assert!(!hall
            .iter()
            .any(|entry| entry.contains("locked") || entry.contains("other player")));
        assert_eq!(
            store
                .recall_for_epoch_and_timelines("ns", 4, &["courtyard".into()], 96)
                .len(),
            1
        );
        assert_eq!(
            store
                .recall_for_epoch_and_timelines("ns", 4, &["other".into()], 96)
                .len(),
            1
        );
    }

    #[test]
    fn memory_retention_expanded_history_survives_reopen_and_slot_clear() {
        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .canonicalize()
            .unwrap();
        let path = root.join(format!(
            ".memory-retention-test-{}-{}.sqlite",
            std::process::id(),
            crate::provider::now_ms()
        ));
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let db = Fixture(path);

        {
            let store = ProviderStore::open(&db.0).unwrap();
            store
                .append_memory(
                    "ns",
                    "tenant",
                    "player",
                    "slot",
                    "seen",
                    "legacy field note",
                )
                .unwrap();
            for idx in 0..140 {
                store
                    .append_memory_for_epoch(
                        "ns",
                        "tenant",
                        "player",
                        "slot",
                        1,
                        "seen",
                        &format!("old session {idx}"),
                    )
                    .unwrap();
            }
            store
                .append_memory(
                    "other",
                    "tenant",
                    "player",
                    "other-slot",
                    "seen",
                    "separate",
                )
                .unwrap();
        }

        {
            let store = ProviderStore::open(&db.0).unwrap();
            assert_eq!(store.recall_for_epoch("ns", 2, 1), ["legacy field note"]);
            assert_eq!(
                store.recall_for_epoch("ns", 1, CAPACITY as usize).len(),
                141
            );
            assert_eq!(store.clear_memories_for_slot("slot").unwrap(), 141);
        }

        let store = ProviderStore::open(&db.0).unwrap();
        assert!(store.recall_recent("ns", CAPACITY as usize).is_empty());
        assert_eq!(store.recall_recent("other", 1), ["separate"]);
    }
}
