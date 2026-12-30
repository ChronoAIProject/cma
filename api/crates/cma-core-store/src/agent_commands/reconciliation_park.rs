//! Reconciliation disposition is metadata on the existing command, independent
//! of its public status and of command admission, claims and dispatch.
mod recovery;
pub mod rules;

use layer2_core::sandbox::agent_io::CommandLedgerError;
use layer2_core::AgentId;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{agent_log_codec::log_id, CoreStore, DOCUMENT_SCHEMA_VERSION};

use super::ApplyError;

use super::command_review::RECONCILIATION_MARKER as FIELD;
use super::reconciliation_filter::{
    active, Reason, DISPATCH, STOP_RESPONSE_FAILURE_CHECKED, STOP_RESPONSE_RECHECK,
};

const RETRY_MINUTES: i32 = 1;

#[derive(Clone, Copy, Debug)]
pub struct Block {
    id: Uuid,
    pub reason: Reason,
}

pub enum MalformedDisposition {
    UnsupportedSchema,
    Unchanged,
    Recorded(Block),
}

impl Block {
    fn new(reason: Reason) -> Self {
        Self {
            id: Uuid::new_v4(),
            reason,
        }
    }

    fn identity(self) -> Document {
        doc! {format!("{FIELD}.id"):self.id.to_string()}
    }

    pub fn log(self, command: &str, agent: Option<&str>) {
        tracing::warn!(
            target: "cma::store::agent_commands::reconcile_park",
            event = "agent_command_reconciliation_blocked",
            command_sha256 = %digest(command),
            agent_sha256 = agent.map(digest).as_deref(),
            reason = self.reason.code(),
            disposition = if self.reason.parked() { "parked" } else { "deferred" },
            "Agent command reconciliation blocked"
        );
    }
}

fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

// formal: core — Classify the currently observed mark using its stored values. | BSON Document | Forward the exact typed fields to the disposition rule. | agent_commands::reconciliation_park::rules::stored_disposition
fn disposition(row: &Document) -> rules::StoredDisposition {
    current_marker(row).map_or(rules::StoredDisposition::Inactive, |marker| {
        rules::stored_disposition(
            marker.get_bool("parked").ok(),
            marker
                .get_datetime("retry_after")
                .ok()
                .map(|at| at.timestamp_millis()),
            marker.get_str("reason").ok(),
        )
    })
}

// formal: core — Retain a permanent park or a retry whose expiry is strictly in the future. | BSON clock | Read the clock only for deferred retries. | agent_commands::reconciliation_park::rules::blocked_at
pub fn blocked(row: &Document) -> bool {
    let disposition = disposition(row);
    let now = match disposition {
        rules::StoredDisposition::Deferred(_) => {
            Some(mongodb::bson::DateTime::now().timestamp_millis())
        }
        _ => None,
    };
    rules::blocked_at(disposition, now)
}

// formal: core — Project the permanent park outcome for the current marker. | BSON Document | Classify the current marker through the same disposition rule. | agent_commands::reconciliation_park::rules::stored_disposition
pub fn parked(row: &Document) -> bool {
    matches!(disposition(row), rules::StoredDisposition::Parked { .. })
}

// formal: core — Read the stored marker and require exact revision and dispatch identity. | BSON | Decode the stored version and compare the original BSON values. | rules::current_marker
fn current_marker(row: &Document) -> Option<&Document> {
    let marker = row.get_document(FIELD).ok()?;
    let current = rules::current_marker(
        marker.get_i32("version").ok(),
        marker.get("command_revision"),
        row.get("revision"),
        &Bson::Null,
        marker.get("operation_sequence"),
        dispatch(row)
            .ok()
            .and_then(|dispatch| dispatch.get("operation_sequence")),
        |left, right| left == right,
    );
    current.then_some(marker)
}

// formal: core — Apply the matched-reason predecessor gate, then select the retained target-loss reason. | agent_commands::reconciliation_park::rules::requires_predecessor_check | agent_commands::reconciliation_park::rules::select_target_loss
fn unchecked_target_loss(marker: &Document) -> Option<Reason> {
    let reason = marker.get_str("reason").ok()?;
    // Predecessors checked only failed writes. Retain the original reason
    // after the complete check, including on a permanent target-loss park.
    if !rules::requires_predecessor_check(
        reason,
        marker.get_bool("parked").ok(),
        marker.get_bool(STOP_RESPONSE_FAILURE_CHECKED).ok(),
        marker.get_str(STOP_RESPONSE_RECHECK).ok(),
    ) {
        return None;
    }
    rules::select_target_loss(Some(reason), None)
}

// formal: open — Apply the predecessor check only to the currently observed marker.
pub fn unchecked_predecessor_park(row: &Document) -> bool {
    current_marker(row)
        .and_then(unchecked_target_loss)
        .is_some()
}

// formal: core — Select the priority target-loss reason from the retained marker. | agent_commands::reconciliation_park::rules::select_target_loss
pub fn stop_response_recheck(row: &Document) -> Option<Reason> {
    let marker = current_marker(row)?;
    let current = marker.get_str("reason").ok();
    let original = marker.get_str(STOP_RESPONSE_RECHECK).ok();
    rules::select_target_loss(current, original)
}

// formal: core — Review only a current invalid-evidence park. | BSON Document | Project the review flag from the proved disposition. | agent_commands::reconciliation_park::rules::stored_disposition
pub fn requires_review(row: &Document) -> bool {
    matches!(
        disposition(row),
        rules::StoredDisposition::Parked { review: true }
    )
}

// formal: open — Bind the same row, source, reason, check flags and exact operation sequence.
fn marker(
    block: Block,
    row: &Document,
    agent: Option<&Document>,
    operation_sequence: Option<&Bson>,
    source: &str,
) -> Document {
    let command = row.get_str("_id").unwrap_or_default();
    let agent_id = agent.and_then(|agent| agent.get_str("_id").ok());
    let mut marker = doc! {
        "version":1_i32,
        "id":block.id.to_string(),
        "reason":block.reason.code(),
        "parked":block.reason.parked(),
        "command_revision":row.get("revision").cloned().unwrap_or(Bson::Null),
        "command_sha256":digest(command),
        "agent_sha256":agent_id.map(digest),
        "source":source,
    };
    if let Some(sequence) = operation_sequence {
        marker.insert("operation_sequence", sequence.clone());
    }
    if block.reason.stop_response_target_loss() {
        marker.insert(STOP_RESPONSE_FAILURE_CHECKED, true);
        marker.insert(STOP_RESPONSE_RECHECK, block.reason.code());
    } else if let Some(original) = stop_response_recheck(row) {
        marker.insert(STOP_RESPONSE_RECHECK, original.code());
    }
    marker
}

// formal: open — Use the same retry delay, retained first timestamp and server time for either disposition.
fn update(block: Block, marker: Document) -> Vec<Document> {
    let retry_after = if block.reason.parked() {
        Bson::Null
    } else {
        doc! {"$dateAdd":{"startDate":"$$NOW","unit":"minute","amount":RETRY_MINUTES}}.into()
    };
    vec![doc! {"$set":{FIELD:{"$mergeObjects":[
        {"$literal":marker},
        {"first_at":{"$ifNull":[format!("${FIELD}.first_at"),"$$NOW"]},
            "last_at":"$$NOW","retry_after":retry_after},
    ]}}}]
}

// formal: open — Match the original identity and whole stored row.
fn exact(row: &Document) -> Result<Document, CommandLedgerError> {
    Ok(
        doc! {"_id":row.get("_id").ok_or(CommandLedgerError::Corrupt)?,
        "$expr":{"$eq":["$$ROOT",{"$literal":row}]}},
    )
}

// formal: open — Read the precise nested dispatch path or refuse a corrupt row.
fn dispatch(row: &Document) -> Result<&Document, CommandLedgerError> {
    row.get_document("record")
        .and_then(|record| record.get_document("work"))
        .and_then(|work| work.get_document("dispatch"))
        .map_err(|_| CommandLedgerError::Corrupt)
}

// formal: open — Preserve the full match and stale disposition refusal.
fn command_filter(row: &Document) -> Result<Document, CommandLedgerError> {
    if stop_response_recheck(row).is_some() {
        return exact_disposition_filter(row);
    }
    let dispatch = dispatch(row)?;
    Ok(doc! {
        "_id": row.get("_id").ok_or(CommandLedgerError::Corrupt)?,
        "revision": row.get_i64("revision").map_err(|_| CommandLedgerError::Corrupt)?,
        "status": row.get_str("status").map_err(|_| CommandLedgerError::Corrupt)?,
        "$expr": {"$and": [
            {"$eq": [format!("${DISPATCH}"), {"$literal": dispatch}]},
            {"$not": [active()]},
        ]},
    })
}

// formal: open — Retain the unchecked predecessor exception to the active-marker guard.
fn exact_disposition_filter(row: &Document) -> Result<Document, CommandLedgerError> {
    let filter = exact(row)?;
    if unchecked_predecessor_park(row) {
        return Ok(filter);
    }
    Ok(doc! {"$and": [filter, {"$expr": {"$not": [active()]}}]})
}

// formal: open — Add the unchanged Agent or lane to the write set and require one match.
async fn fence_dependency(
    collection: &Collection<Document>,
    row: &Document,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let result = collection
        .update_one(
            exact(row)?,
            doc! {"$inc":{"command_reconciliation_fence":1_i64}},
        )
        .session(session)
        .await?;
    if result.modified_count != 1 {
        return Err(CommandLedgerError::Conflict.into());
    }
    Ok(())
}

impl CoreStore {
    // formal: open — Compare and acknowledge only the retained unchecked response park.
    pub async fn confirm_stop_response_checked(
        &self,
        row: &Document,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let reason = current_marker(row)
            .and_then(unchecked_target_loss)
            .ok_or(CommandLedgerError::Conflict)?;
        let updated = self
            .command_rows()
            .update_one(
                exact(row)?,
                doc! {"$set": {
                    format!("{FIELD}.{STOP_RESPONSE_FAILURE_CHECKED}"): true,
                    format!("{FIELD}.{STOP_RESPONSE_RECHECK}"): reason.code(),
                }},
            )
            .session(session)
            .await?;
        if updated.modified_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }
    // formal: open — Fence and restore exactly the contradictory source row in the caller’s session.
    pub async fn fence_legacy_reconciliation_evidence_in_session(
        &self,
        agent: &AgentId,
        sequence: u64,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        const FENCE: &str = "command_reconciliation_evidence_fence";
        let id = log_id(agent, sequence);
        let row = self
            .agent_log_rows()
            .find_one(doc! {"_id": &id})
            .session(&mut *session)
            .await?
            .ok_or(CommandLedgerError::Conflict)?;
        let mut filter = exact(&row)?;
        filter.insert(FENCE, doc! {"$exists": false});
        // The read shares the fold's snapshot. A real write conflicts with a
        // replacement of this row even when the repair leaves the Agent untouched.
        let fenced = self
            .agent_log_rows()
            .update_one(filter, doc! {"$set": {FENCE: true}})
            .session(&mut *session)
            .await?;
        if fenced.modified_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        // Keep the immutable evidence bytes, including any retained digest, intact
        // when the transaction becomes visible.
        let restored = self
            .agent_log_rows()
            .update_one(doc! {"_id": &id, FENCE: true}, doc! {"$unset": {FENCE: ""}})
            .session(session)
            .await?;
        if restored.modified_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }

    // formal: open — Fence the original dependencies before recording the exact park or retry.
    pub async fn record_reconciliation_block_in_session(
        &self,
        command: &Document,
        reason: Reason,
        agent: Option<&Document>,
        lane: Option<&Document>,
        source: &str,
        session: &mut ClientSession,
    ) -> Result<Block, ApplyError> {
        let block = Block::new(reason);
        // Make the dependencies part of the write set for a permanent park. A
        // concurrently repaired dependency or settled command must win the race.
        if reason.parked() {
            if let Some(agent) = agent {
                fence_dependency(&self.agents(), agent, &mut *session).await?;
            }
            if let Some(lane) = lane {
                fence_dependency(&self.command_lanes(), lane, &mut *session).await?;
            }
        }
        let result = self
            .command_rows()
            .update_one(
                command_filter(command)?,
                update(
                    block,
                    marker(
                        block,
                        command,
                        agent,
                        dispatch(command)?.get("operation_sequence"),
                        source,
                    ),
                ),
            )
            .session(session)
            .await?;
        if result.modified_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(block)
    }

    // formal: open — Refuse a changed or active disposition and keep the original malformed reason.
    pub async fn record_malformed_reconciliation(
        &self,
        row: &Document,
        source: &str,
    ) -> Result<MalformedDisposition, CommandLedgerError> {
        // Only the supported command schema defines the reconciliation marker.
        if cma_kit_mongo::require_version(row, DOCUMENT_SCHEMA_VERSION).is_err() {
            return Ok(MalformedDisposition::UnsupportedSchema);
        }
        let reason = if stop_response_recheck(row).is_some() {
            Reason::InvalidEvidence
        } else {
            Reason::MalformedEnvelope
        };
        let block = Block::new(reason);
        let sequence = dispatch(row)
            .ok()
            .and_then(|dispatch| dispatch.get("operation_sequence"));
        let changed = self
            .command_rows()
            .update_one(
                exact_disposition_filter(row)?,
                update(block, marker(block, row, None, sequence, source)),
            )
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        Ok(if changed.modified_count == 1 {
            MalformedDisposition::Recorded(block)
        } else {
            MalformedDisposition::Unchanged
        })
    }

    // formal: open — Match only the requested command and retained block identity in the causal session.
    pub async fn has_reconciliation_block_in_session(
        &self,
        command: &str,
        block: Block,
        session: &mut ClientSession,
    ) -> Result<bool, CommandLedgerError> {
        let mut filter = block.identity();
        filter.insert("_id", command);
        self.command_rows()
            .find_one(filter)
            .projection(doc! {"_id":1})
            .max_time(std::time::Duration::from_secs(2))
            .session(session)
            .await
            .map(|found| found.is_some())
            .map_err(|_| CommandLedgerError::Unavailable)
    }
}
