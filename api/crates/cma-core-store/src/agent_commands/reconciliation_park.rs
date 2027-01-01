//! Reconciliation disposition is metadata on the existing command, independent
//! of its public status and of command admission, claims and dispatch.
mod confirmation;
mod recovery;
pub mod retry_plan;
pub mod rules;
pub mod write_plan;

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

use write_plan::{ParkEvidenceWrite, ParkFilterMode, ParkMarkerInput, ParkWrite};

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
    // formal: no decision — Allocate the park ID and retain the supplied reason.
    fn new(reason: Reason) -> Self {
        Self {
            id: Uuid::new_v4(),
            reason,
        }
    }

    // formal: core — Emit the observed reconciliation log. | tracing and SHA-256 | Use the original labels and disposition from the reason. | agent_commands::reconciliation_reason::Reason::parked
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

// formal: no decision — Render the SHA-256 of the supplied identifier.
fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

// formal: core — Classify the currently observed mark using its stored values. | BSON Document | Forward the exact typed fields to the disposition rule. | agent_commands::reconciliation_park::rules::stored_disposition
fn disposition(row: &Document) -> rules::StoredDisposition {
    let Some(marker) = current_marker(row) else {
        return rules::StoredDisposition::Inactive;
    };
    rules::stored_disposition(
        marker.get_bool("parked").ok(),
        marker
            .get_datetime("retry_after")
            .ok()
            .map(|at| at.timestamp_millis()),
        marker.get_str("reason").ok(),
    )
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

// formal: core — Read the stored marker and require exact revision and dispatch identity. | BSON | Decode the stored version and compare the original BSON values. | agent_commands::reconciliation_park::rules::current_marker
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

// formal: core — Apply the matched-reason predecessor gate, then select the retained target-loss reason. | BSON Document | Forward the exact marker flags and reason, then call select_target_loss for target loss. | agent_commands::reconciliation_park::rules::requires_predecessor_check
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

// formal: core — Apply the predecessor check to the current marker. | BSON Document | Read through current_marker before the existing target-loss decision. | agent_commands::reconciliation_park::rules::requires_predecessor_check
pub fn unchecked_predecessor_park(row: &Document) -> bool {
    let Some(marker) = current_marker(row) else {
        return false;
    };
    unchecked_target_loss(marker).is_some()
}

// formal: core — Select the priority target-loss reason from the retained marker. | BSON Document | Read the exact current and retained reason strings in the applicable marker. | agent_commands::reconciliation_park::rules::select_target_loss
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

// formal: core — Bind the same row, source, reason, check flags and exact operation sequence. | BSON and SHA-256 | Encode the original marker projection and hash its selected command and Agent identifiers. | agent_commands::reconciliation_park::write_plan::park_marker
fn marker(
    block: Block,
    row: &Document,
    agent: Option<&Document>,
    operation_sequence: Option<&Bson>,
    source: &str,
) -> Document {
    let id = block.id.to_string();
    let plan = write_plan::park_marker(ParkMarkerInput {
        id: &id,
        reason: block.reason,
        command: row.get_str("_id").ok(),
        agent: agent.and_then(|agent| agent.get_str("_id").ok()),
        revision: row.get("revision"),
        fallback_revision: &Bson::Null,
        sequence: operation_sequence,
        source,
        retained_target_loss: stop_response_recheck(row),
    });
    let mut marker = doc! {
        "version": plan.version,
        "id": plan.id,
        "reason": plan.reason.code(),
        "parked": plan.parked,
        "command_revision": plan.revision,
        "command_sha256": digest(plan.command),
        "agent_sha256": plan.agent.map(digest),
        "source": plan.source,
    };
    if let Some(sequence) = plan.sequence {
        marker.insert("operation_sequence", sequence.clone());
    }
    if plan.checked {
        marker.insert(STOP_RESPONSE_FAILURE_CHECKED, true);
    }
    if let Some(original) = plan.recheck {
        marker.insert(STOP_RESPONSE_RECHECK, original.code());
    }
    marker
}

// formal: core — Use the same retry delay, retained first timestamp and server time for either disposition. | MongoDB BSON update | Use the plan in the original literal marker merge, first_at fallback and last_at assignment. | agent_commands::reconciliation_park::write_plan::park_clock_update
fn update(block: Block, marker: Document) -> Vec<Document> {
    let plan = write_plan::park_clock_update(block.reason, &marker);
    let retry_after = match plan.retry_minutes {
        None => Bson::Null,
        Some(minutes) => {
            doc! {"$dateAdd":{"startDate":plan.server_time,"unit":"minute","amount":minutes}}.into()
        }
    };
    vec![doc! {"$set":{FIELD:{"$mergeObjects":[
        {"$literal":plan.marker},
        {"first_at":{"$ifNull":[format!("${FIELD}.first_at"),plan.server_time]},
            "last_at":plan.server_time,"retry_after":retry_after},
    ]}}}]
}

// formal: core — Match the original identity and whole stored row. | BSON Document | Require the original raw identifier and compare the exact original row through a $literal. | agent_commands::reconciliation_park::write_plan::park_exact_snapshot
fn exact(row: &Document) -> Result<Document, CommandLedgerError> {
    let snapshot =
        write_plan::park_exact_snapshot(row, row.get("_id")).ok_or(CommandLedgerError::Corrupt)?;
    Ok(doc! {"_id":snapshot.id,"$expr":{"$eq":["$$ROOT",{"$literal":snapshot.row}]}})
}

// formal: core — Read the precise nested dispatch path or refuse a corrupt row. | BSON Document | Read the plan path as three Documents and keep the same corruption variant. | agent_commands::reconciliation_park::write_plan::park_dispatch_path
fn dispatch(row: &Document) -> Result<&Document, CommandLedgerError> {
    let (record, work, dispatch) = write_plan::park_dispatch_path();
    row.get_document(record)
        .and_then(|record| record.get_document(work))
        .and_then(|work| work.get_document(dispatch))
        .map_err(|_| CommandLedgerError::Corrupt)
}

// formal: core — Preserve the full match and stale disposition refusal. | BSON Document | Choose the retained snapshot with park_filter_mode. Otherwise decode Int64 revision, status and dispatch and exclude an active disposition. | agent_commands::reconciliation_park::write_plan::park_dispatch_write
fn command_filter(row: &Document) -> Result<Document, CommandLedgerError> {
    if write_plan::park_filter_mode(stop_response_recheck(row)) == ParkFilterMode::ExactRetainedRow
    {
        return exact_disposition_filter(row);
    }
    let dispatch = dispatch(row)?;
    let plan = write_plan::park_dispatch_write(
        row.get("_id"),
        row.get_i64("revision").ok(),
        row.get_str("status").ok(),
        dispatch,
    )
    .ok_or(CommandLedgerError::Corrupt)?;
    Ok(doc! {
        "_id": plan.command,
        "revision": plan.revision,
        "status": plan.status,
        "$expr": {"$and": [
            {"$eq": [format!("${DISPATCH}"), {"$literal": plan.dispatch}]},
            {"$not": [active()]},
        ]},
    })
}

// formal: core — Retain the unchecked predecessor exception to the active-marker guard. | BSON Document | Match the exact row and exclude active markers except for the current unchecked predecessor. | agent_commands::reconciliation_park::write_plan::park_exclude_active
fn exact_disposition_filter(row: &Document) -> Result<Document, CommandLedgerError> {
    let filter = exact(row)?;
    if !write_plan::park_exclude_active(current_marker(row).and_then(unchecked_target_loss)) {
        return Ok(filter);
    }
    Ok(doc! {"$and": [filter, {"$expr": {"$not": [active()]}}]})
}

// formal: core — Add the unchanged Agent or lane to the write set and require one modification. | MongoDB driver | Apply the signed increment from park_dependency_increment to the exact snapshot and require one modification. | agent_commands::reconciliation_park::write_plan::park_modified_once
async fn fence_dependency(
    collection: &Collection<Document>,
    row: &Document,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let (field, increment) = write_plan::park_dependency_increment();
    let result = collection
        .update_one(exact(row)?, doc! {"$inc":{field:increment}})
        .session(session)
        .await?;
    if !write_plan::park_modified_once(result.modified_count) {
        return Err(CommandLedgerError::Conflict.into());
    }
    Ok(())
}

impl CoreStore {
    // formal: core — Compare and acknowledge only the retained unchecked response park. | MongoDB driver and BSON | Acknowledge the current unchecked target loss in the same session, using park_modified_once for the driver result. | agent_commands::reconciliation_park::write_plan::park_confirmation
    pub async fn confirm_stop_response_checked(
        &self,
        row: &Document,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let confirmation =
            write_plan::park_confirmation(current_marker(row).and_then(unchecked_target_loss))
                .ok_or(CommandLedgerError::Conflict)?;
        let updated = self
            .command_rows()
            .update_one(
                exact(row)?,
                doc! {"$set": {
                    format!("{FIELD}.{STOP_RESPONSE_FAILURE_CHECKED}"): confirmation.checked,
                    format!("{FIELD}.{STOP_RESPONSE_RECHECK}"): confirmation.retained_reason.code(),
                }},
            )
            .session(session)
            .await?;
        if !write_plan::park_modified_once(updated.modified_count) {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }
    // formal: core — Fence and restore exactly the contradictory source row in the caller’s session. | MongoDB driver and BSON | Apply the ordered exact evidence plan on the caller session, checking park_modified_once after each write. | agent_commands::reconciliation_park::write_plan::park_evidence_write_order
    pub async fn fence_legacy_reconciliation_evidence_in_session(
        &self,
        agent: &AgentId,
        sequence: u64,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let id = log_id(agent, sequence);
        let row = self
            .agent_log_rows()
            .find_one(doc! {"_id": &id})
            .session(&mut *session)
            .await?
            .ok_or(CommandLedgerError::Conflict)?;
        // Fence the row from the fold's snapshot, then restore its immutable evidence bytes.
        for effect in write_plan::park_evidence_write_order(&row, &id) {
            let result = match effect {
                ParkEvidenceWrite::Fence { row, field } => {
                    let mut filter = exact(row)?;
                    filter.insert(field, doc! {"$exists": false});
                    self.agent_log_rows()
                        .update_one(filter, doc! {"$set": {field: true}})
                        .session(&mut *session)
                        .await?
                }
                ParkEvidenceWrite::Restore { id, field } => {
                    self.agent_log_rows()
                        .update_one(doc! {"_id": id, field: true}, doc! {"$unset": {field: ""}})
                        .session(&mut *session)
                        .await?
                }
            };
            if !write_plan::park_modified_once(result.modified_count) {
                return Err(CommandLedgerError::Conflict.into());
            }
        }
        Ok(())
    }

    // formal: core — Fence the original dependencies before recording the exact park or retry. | MongoDB driver and BSON | Execute the plan in the supplied session and preserve the original first conflict and driver refusal. | agent_commands::reconciliation_park::write_plan::park_write_order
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
        for write in write_plan::park_write_order(reason, command, agent, lane)
            .into_iter()
            .flatten()
        {
            match write {
                ParkWrite::FenceAgent(row) => {
                    fence_dependency(&self.agents(), row, &mut *session).await?;
                }
                ParkWrite::FenceLane(row) => {
                    fence_dependency(&self.command_lanes(), row, &mut *session).await?;
                }
                ParkWrite::WriteCommand(row) => {
                    let result = self
                        .command_rows()
                        .update_one(
                            command_filter(row)?,
                            update(
                                block,
                                marker(
                                    block,
                                    row,
                                    agent,
                                    dispatch(row)?.get("operation_sequence"),
                                    source,
                                ),
                            ),
                        )
                        .session(&mut *session)
                        .await?;
                    if !write_plan::park_modified_once(result.modified_count) {
                        return Err(CommandLedgerError::Conflict.into());
                    }
                }
            }
        }
        Ok(block)
    }

    // formal: core — Refuse a changed or active disposition and keep the original malformed reason. | MongoDB driver and BSON | Require the retained schema, choose the reason, use the exact guard and require one modification to record. | agent_commands::reconciliation_park::write_plan::park_malformed_reason
    pub async fn record_malformed_reconciliation(
        &self,
        row: &Document,
        source: &str,
    ) -> Result<MalformedDisposition, CommandLedgerError> {
        // Only the supported command schema defines the reconciliation marker.
        if cma_kit_mongo::require_version(row, DOCUMENT_SCHEMA_VERSION).is_err() {
            return Ok(MalformedDisposition::UnsupportedSchema);
        }
        let reason = write_plan::park_malformed_reason(stop_response_recheck(row));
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
        Ok(if write_plan::park_modified_once(changed.modified_count) {
            MalformedDisposition::Recorded(block)
        } else {
            MalformedDisposition::Unchanged
        })
    }

    // formal: core — Match only the requested command and retained block identity in the causal session. | MongoDB driver and BSON | Query the same session using the exact two identifiers, duration and original identity-only projection. | agent_commands::reconciliation_park::write_plan::park_readback
    pub async fn has_reconciliation_block_in_session(
        &self,
        command: &str,
        block: Block,
        session: &mut ClientSession,
    ) -> Result<bool, CommandLedgerError> {
        let id = block.id.to_string();
        let plan = write_plan::park_readback(command, &id);
        let filter = doc! {format!("{FIELD}.id"): plan.park_id, "_id": plan.command};
        self.command_rows()
            .find_one(filter)
            .projection(doc! {"_id":1})
            .max_time(std::time::Duration::from_secs(plan.seconds))
            .session(session)
            .await
            .map(|found| found.is_some())
            .map_err(|_| CommandLedgerError::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_disposition_keeps_bson_widths_and_the_unchecked_exception() {
        let mut row = doc! {
            "_id": "command-1",
            "revision": 8_i64,
            "status": "claimed",
            "record": {"work":{"dispatch":{"operation_sequence":5_i64}}},
            FIELD: {
                "version": 1_i32,
                "command_revision": 8_i64,
                "operation_sequence": 5_i64,
                "reason": "stop_response_turn_changed",
                "parked": true,
            },
        };
        let snapshot = doc! {"_id":"command-1", "$expr":{"$eq":["$$ROOT",{"$literal":&row}]}};
        assert_eq!(command_filter(&row).unwrap(), snapshot);

        let marker = row.get_document_mut(FIELD).unwrap();
        marker.insert(STOP_RESPONSE_FAILURE_CHECKED, true);
        marker.insert(STOP_RESPONSE_RECHECK, "stop_response_turn_changed");
        let snapshot = doc! {"_id":"command-1", "$expr":{"$eq":["$$ROOT",{"$literal":&row}]}};
        assert_eq!(
            command_filter(&row).unwrap(),
            doc! {
                "$and":[snapshot, {"$expr":{"$not":[active()]}}],
            }
        );

        row.remove(FIELD);
        let dispatch = doc! {"operation_sequence":5_i64};
        assert_eq!(
            command_filter(&row).unwrap(),
            doc! {
                "_id":"command-1","revision":8_i64,"status":"claimed",
                "$expr":{"$and":[{"$eq":["$record.work.dispatch",{"$literal":dispatch}]},{"$not":[active()]}]},
            }
        );
        row.insert("revision", 8_i32);
        assert!(matches!(
            command_filter(&row),
            Err(CommandLedgerError::Corrupt)
        ));
    }

    #[test]
    fn park_pipeline_preserves_first_time_and_uses_literal_marker_and_server_clock() {
        let id = Uuid::nil();
        let row = doc! {"_id":"command-1","revision":8_i64};
        let sequence = Bson::Int64(5);
        let block = Block {
            id,
            reason: Reason::EvidenceRead,
        };
        let saved = marker(block, &row, None, Some(&sequence), "fixture");
        assert_eq!(saved.get_i32("version").unwrap(), 1);
        assert_eq!(
            saved.get_str("id").unwrap(),
            "00000000-0000-0000-0000-000000000000"
        );
        assert_eq!(saved.get_i64("command_revision").unwrap(), 8);
        assert_eq!(saved.get_i64("operation_sequence").unwrap(), 5);
        assert_eq!(saved.get_str("source").unwrap(), "fixture");
        assert_eq!(saved.get("agent_sha256"), Some(&Bson::Null));
        assert!(!saved.contains_key(STOP_RESPONSE_FAILURE_CHECKED));
        let stages = update(block, saved.clone());
        assert_eq!(
            stages,
            vec![doc! {"$set":{FIELD:{"$mergeObjects":[
                {"$literal":saved},
                {"first_at":{"$ifNull":["$command_reconciliation_block_v1.first_at","$$NOW"]},
                    "last_at":"$$NOW","retry_after":{"$dateAdd":{"startDate":"$$NOW","unit":"minute","amount":1_i32}}},
            ]}}}]
        );
    }
}
