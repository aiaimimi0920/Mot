//! Paid commands are reserved before interrupting a goal, pulling context or
//! contacting a model. A missing HTTP reply is not permission to execute again.
use super::{ProviderService, Value};
use g2a_origin::sha256::domain_sha256_hex;
use serde::Deserialize;
use serde_json::json;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

const MAX_IDS: usize = 4096;
const MAX_RECEIPTS: usize = 32;
const MAX_BYTES: usize = 2 << 20;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    request_id: String,
    command: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lookup {
    request_id: String,
    command_digest: String,
}

struct Receipt {
    id: u128,
    digest: String,
    bytes: Arc<[u8]>,
}

#[derive(Default)]
pub(super) struct CommandReceipts {
    // Keep tombstones even when privacy reset, eviction or a failed invocation
    // removes the full result. A full session must be replaced, not recycled.
    reserved: HashSet<u128>,
    pending: HashMap<u128, String>,
    recent: VecDeque<Receipt>,
    bytes: usize,
}

impl CommandReceipts {
    pub(super) fn forget_contents(&mut self) {
        self.pending.clear();
        self.recent.clear();
        self.bytes = 0;
    }

    fn begin(
        &mut self,
        id: u128,
        digest: &str,
        lookup: bool,
        active: bool,
    ) -> Result<Option<Arc<[u8]>>, &'static str> {
        if let Some(item) = self.recent.iter().find(|r| r.id == id) {
            return if item.digest == digest {
                Ok(Some(Arc::clone(&item.bytes)))
            } else {
                Err("command_conflict")
            };
        }
        if let Some(existing) = self.pending.get(&id) {
            return Err(if existing == digest {
                "command_pending"
            } else {
                "command_conflict"
            });
        }
        if self.reserved.contains(&id) {
            return Err("command_receipt_unavailable");
        }
        if lookup {
            return Err("command_unknown");
        }
        if !active {
            return Err("session_not_active");
        }
        if self.reserved.len() >= MAX_IDS {
            return Err("command_capacity");
        }
        self.reserved.insert(id);
        self.pending.insert(id, digest.to_owned());
        Ok(None)
    }

    fn finish(&mut self, id: u128, result: Option<Arc<[u8]>>) {
        // A clear or epoch transition while the model ran also fences late writes.
        let (Some(digest), Some(bytes)) = (self.pending.remove(&id), result) else {
            return;
        };
        if bytes.len() > MAX_BYTES {
            return;
        }
        self.bytes += bytes.len();
        self.recent.push_back(Receipt { id, digest, bytes });
        while self.recent.len() > MAX_RECEIPTS || self.bytes > MAX_BYTES {
            self.bytes -= self.recent.pop_front().unwrap().bytes.len();
        }
    }
}

fn lower_hex(s: &str, length: usize) -> bool {
    s.len() == length
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn error(status: u16, code: &str) -> (u16, Value) {
    (status, json!({"ok":false,"error":code}))
}

impl ProviderService {
    pub(in crate::provider) fn command_response(
        &self,
        psid: &str,
        body: &[u8],
        lookup: bool,
    ) -> (u16, Value) {
        let (request_id, digest, command) = if lookup {
            let Ok(req) = serde_json::from_slice::<Lookup>(body) else {
                return error(400, "invalid_lookup");
            };
            if !req
                .command_digest
                .strip_prefix("sha256:")
                .is_some_and(|d| lower_hex(d, 64))
            {
                return error(400, "invalid_digest");
            }
            (req.request_id, req.command_digest, None)
        } else {
            let Ok(req) = serde_json::from_slice::<Command>(body) else {
                return error(400, "invalid_command");
            };
            if req.command.is_empty()
                || req.command.len() > 8192
                || req.command != req.command.trim()
            {
                return error(400, "invalid_command");
            }
            let digest = domain_sha256_hex("mot.command.v1", req.command.as_bytes());
            (req.request_id, digest, Some(req.command))
        };
        if !lower_hex(&request_id, 32) {
            return error(400, "invalid_request_id");
        }
        let id = u128::from_str_radix(&request_id, 16).unwrap();
        let session = match self.lookup_session(psid) {
            Ok(s) => s,
            Err(e) if e == "session_not_found" => return error(404, "session_not_found"),
            Err(_) => return error(500, "session_unavailable"),
        };
        let cached = {
            let Ok(mut s) = session.lock() else {
                return error(500, "session_unavailable");
            };
            let active = s.state == "active";
            match s.commands.begin(id, &digest, lookup, active) {
                Ok(item) => item,
                Err("command_unknown") => return error(404, "command_unknown"),
                Err(reason) => return error(409, reason),
            }
        };
        let replayed = cached.is_some();
        let result = if let Some(bytes) = cached {
            serde_json::from_slice(&bytes).expect("stored JSON command receipt")
        } else {
            let Some(command) = command else {
                return error(500, "lookup_cannot_execute");
            };
            let outcome =
                self.invoke_session(psid, json!({"trigger":"player_command","command":command}));
            let bytes = outcome
                .as_ref()
                .ok()
                .map(|v| Arc::from(v.to_string().into_bytes()));
            let Ok(mut s) = session.lock() else {
                return error(500, "session_unavailable");
            };
            s.commands.finish(id, bytes);
            match outcome {
                Ok(v) => v,
                Err(_) => return error(409, "command_receipt_unavailable"),
            }
        };
        (
            200,
            json!({"ok":true,"request_id":request_id,"command_digest":digest,
                     "replayed":replayed,"result":result}),
        )
    }
}

#[cfg(test)]
#[path = "command_receipts_tests.rs"]
mod tests;
