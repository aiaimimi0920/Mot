//! Assemble the model's memory view without changing stored history.
use super::*;
use crate::provider::memory_lookup_request as request;
use memory_capture::OBSERVATION_WINDOW;
use memory_dialogue::PreviousQuestions;
use memory_recall::Coverage;

// A full, byte-matched session suffix proves the newest sightings even
// when older rows were pruned. Going beyond it requires the complete count:
// retention can remove a repeated reading in the middle, not just the oldest.
fn recent_series_covered(s: &ProviderSession, len: usize) -> bool {
    let expected = s.epoch_observation_count.min(OBSERVATION_WINDOW as u64) as usize;
    s.epoch_observations.len() == expected
        && (len == expected || len as u64 == s.epoch_observation_count)
}

// Compare the exact serialization, not only rev or entity id. Reuse a single
// scratch buffer while the session lock is held, even for long observations.
fn hot_matches(hot: &VecDeque<Value>, candidates: &[String], exact_suffix: bool) -> bool {
    let mut bytes = Vec::new();
    if exact_suffix {
        let Some(start) = candidates.len().checked_sub(hot.len()) else {
            return false;
        };
        return !hot.is_empty()
            && hot.iter().zip(&candidates[start..]).all(|(obs, row)| {
                bytes.clear();
                serde_json::to_writer(&mut bytes, obs).expect("serializable observation");
                row.as_bytes() == bytes
            });
    }
    hot.iter().rev().take(20).all(|obs| {
        bytes.clear();
        serde_json::to_writer(&mut bytes, obs).expect("serializable observation");
        candidates
            .iter()
            .rev()
            .take(20)
            .any(|row| row.as_bytes() == bytes)
    })
}

impl ProviderService {
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn compose_epoch_memories(
        &self,
        arc_s: &Arc<Mutex<ProviderSession>>,
        namespace: &str,
        epoch: u64,
        cur_context: &Value,
        prior_command_outcomes: &[Value],
        goal_memory_ids: &HashSet<i64>,
        memory_query: Option<&str>,
    ) -> Vec<String> {
        self.compose_epoch_memories_ranked(
            arc_s,
            namespace,
            epoch,
            cur_context,
            prior_command_outcomes,
            goal_memory_ids,
            memory_query,
            MemoryRanking::Local,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn compose_epoch_memories_ranked(
        &self,
        arc_s: &Arc<Mutex<ProviderSession>>,
        namespace: &str,
        epoch: u64,
        cur_context: &Value,
        prior_command_outcomes: &[Value],
        goal_memory_ids: &HashSet<i64>,
        memory_query: Option<&str>,
        ranking: MemoryRanking<'_, '_>,
    ) -> Vec<String> {
        let timelines = extract_allowed_timeline_tags(cur_context);
        let endpoints = memory_query.and_then(request::endpoint_question);
        let epoch_only = endpoints.is_some();
        let epoch_rows = |limit| match timelines.as_slice() {
            [tag] if epoch != 0 => self
                .store
                .epoch_sightings(namespace, epoch, tag, limit)
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let recent_series = endpoints
            .as_ref()
            .is_some_and(|series| matches!(series.span, request::Span::Recent(_)));
        let mut records = if recent_series {
            epoch_rows(OBSERVATION_WINDOW)
        } else if epoch_only {
            epoch_rows(MEMORY_HISTORY_LIMIT)
        } else {
            self.store.recall_excluding_outcomes(
                namespace,
                epoch,
                &timelines,
                MEMORY_HISTORY_LIMIT,
                Some(goal_memory_ids),
            )
        };
        // Focus validators require every row to decode as a strict
        // observation. Success rules out refresh envelopes without a second
        // scan. On mixed histories, separate updates and retry placements only.
        let mut previous = None;
        let direct = memory_query.and_then(|q| {
            if let Some(pair) = &endpoints {
                let select = |rows: &[String]| {
                    memory_recall::focused_endpoints(rows, pair, cur_context, epoch)
                };
                let found = select(&records);
                if recent_series && found.is_none() && records.len() == OBSERVATION_WINDOW {
                    // Rare target: reread a single complete snapshot, never
                    // splice a cold prefix onto a possibly stale suffix.
                    records = epoch_rows(MEMORY_HISTORY_LIMIT);
                    return select(&records);
                }
                return found;
            }
            if let Some(next) = request::followup(q) {
                let turn = PreviousQuestions::read(arc_s, epoch, cur_context)?;
                let focus = memory_recall::focused_followup(
                    &records,
                    &turn.questions,
                    next,
                    cur_context,
                    epoch,
                )?;
                previous = Some(turn);
                return Some(focus);
            }
            memory_recall::focused_placements(&records, q, cur_context, epoch)
                .or_else(|| memory_recall::focused_number(&records, q, cur_context, epoch))
        });
        let (candidates, refreshes) = if direct.is_some() || epoch_only {
            (records, Vec::new())
        } else {
            memory_refresh::split(records)
        };
        // Only current projected state can ground references; never assistant
        // prose, older context, or a hidden state field. It stays local.
        let mut hot_refreshes = VecDeque::new();
        let mut dialogue = None;
        // A pending write, reset or changed observation invalidates focus.
        // For epoch readings that means unknown, otherwise rank normally.
        // Never rank under lock.
        let focus = direct
            .or_else(|| {
                if refreshes.is_empty() {
                    return None;
                }
                memory_recall::focused_placements(&candidates, memory_query?, cur_context, epoch)
            })
            .filter(|focus| {
                let Ok(s) = arc_s.lock() else { return false };
                if s.memory_epoch != epoch
                    || previous
                        .as_ref()
                        .is_some_and(|turn| !turn.still_current(&s))
                    || s.last_known_epoch != epoch
                    || Some(s.last_known_rev) != cur_context["rev"].as_u64()
                    || (matches!(focus.coverage, Coverage::FullEpoch)
                        && s.epoch_observation_count != candidates.len() as u64)
                    || (matches!(focus.coverage, Coverage::RecentSeries)
                        && !recent_series_covered(&s, candidates.len()))
                    || (!matches!(focus.coverage, Coverage::Recent)
                        && (!refreshes.is_empty() || !s.epoch_refreshes.is_empty()))
                    || !hot_matches(&s.epoch_observations, &candidates, epoch_only)
                {
                    return false;
                }
                if let Some(turn) = &previous {
                    dialogue = s.linked_dialogue(epoch, turn.questions.len());
                    if dialogue.is_none() {
                        return false;
                    }
                } else {
                    dialogue = s.recall_dialogue(epoch);
                }
                hot_refreshes.clone_from(&s.epoch_refreshes);
                true
            });
        let mut out = if epoch_only || focus.is_some() {
            // All rows fit the local recent lane and byte budget. Just as in
            // select_ranked, no remote ranking or previous hints are needed.
            if let MemoryRanking::Remote(_, Some(capture)) = ranking {
                *capture = Default::default();
            }
            // A ranked sample cannot establish consecutive sightings. Never
            // present arbitrary hot rows as a validated sequence on failure.
            focus.map_or_else(Vec::new, |f| f.rows)
        } else {
            let state_query = memory_input::state_query(cur_context);
            let mut out = match memory_query {
                Some(command) => {
                    memory_recall::select_ranked(candidates, command, &state_query, ranking)
                }
                None => {
                    memory_recall::select_ranked(candidates, &state_query, "", MemoryRanking::Local)
                }
            };
            if let Ok(s) = arc_s.lock() {
                if epoch == 0 || s.memory_epoch == 0 || s.memory_epoch == epoch {
                    for obs in s.epoch_observations.iter().rev().take(20).rev() {
                        let serialized = obs.to_string();
                        if !out.contains(&serialized) {
                            out.push(serialized);
                        }
                    }
                    dialogue = s.recall_dialogue(epoch);
                    if memory_query.is_some() && s.memory_epoch == epoch {
                        hot_refreshes.clone_from(&s.epoch_refreshes);
                    }
                }
            }
            if let Some(command) = memory_query {
                memory_recall::compact_placements(&mut out, command);
            }
            out
        };
        out.extend(dialogue);
        if let Some(command) = memory_query {
            out.extend(memory_refresh::select(
                hot_refreshes
                    .into_iter()
                    .rev()
                    .chain(refreshes.into_iter().rev()),
                command,
            ));
        }
        for po in prior_command_outcomes.iter().rev().take(24).rev() {
            out.push(
                json!({
                    "prior_command_step": {
                        "m": po["method_id"],
                        "args": po["args"],
                        "st": po["state"],
                        "eff": po["effect_summary"],
                    }
                })
                .to_string(),
            );
        }
        out
    }
}
