use layer2_core::sandbox::agent_io::{CommandLane, CommandLease, CommandLedgerError};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::AgentStatus;
use mongodb::bson::{doc, Bson, Document};

use cma_kit_mongo::{record_bson, require_version, signed};

use super::lane_counter_rules::{
    invalid_lane_counters, lane_counters, lane_lease_has_custody, lane_scope_matches,
    StoredLaneFence,
};
use super::lane_settlement_rules::allows_destructive_settlement;
use crate::{
    stored_value::{self, StoredNull},
    DOCUMENT_SCHEMA_VERSION,
};

// formal: core — Report nonpositive counters and refuse a malformed counter before parking. | BSON | Pass both original fields through the shared Int64 reader. | agent_commands::lane_counter_rules::invalid_lane_counters
pub fn invalid_counters(document: &Document) -> Result<bool, CommandLedgerError> {
    invalid_lane_counters(
        stored_value::int64(document.get("last_order"), StoredNull::IsMalformed),
        stored_value::int64(document.get("next_fence"), StoredNull::IsMalformed),
    )
    .map_err(|()| CommandLedgerError::Corrupt)
}

// formal: core — Decode the lane of exactly this Agent. | BSON | Check the schema, then the stored Agent identity, before reading the counters and the retained lease. | agent_commands::lane_counter_rules::lane_scope_matches
pub fn read(document: &Document, agent_id: &str) -> Result<CommandLane, CommandLedgerError> {
    require_version(document, DOCUMENT_SCHEMA_VERSION).map_err(|_| CommandLedgerError::Corrupt)?;
    if !lane_scope_matches(agent_id, document.get_str("_id").ok()) {
        return Err(CommandLedgerError::Corrupt);
    }
    let (last_order, next_fence) = stored_counters(document)?;
    let lease = retained_lease(document, agent_id, next_fence)?;
    Ok(CommandLane {
        last_order,
        next_fence,
        lease,
    })
}

// formal: core — Accept only positive stored counters and default a missing fence to one. | BSON | Observe the original Int64 fields without coercing their BSON types. | agent_commands::lane_counter_rules::lane_counters
fn stored_counters(document: &Document) -> Result<(u64, u64), CommandLedgerError> {
    let last_order = document
        .get_i64("last_order")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let stored_fence = match document.get("next_fence") {
        None => StoredLaneFence::Missing,
        Some(Bson::Int64(value)) => StoredLaneFence::Signed(*value),
        _ => StoredLaneFence::Invalid,
    };
    lane_counters(last_order, stored_fence).ok_or(CommandLedgerError::Corrupt)
}

// formal: core — Retain a stored lease only when this Agent holds it below the next fence. | BSON and RFC3339 | Decode the exact lease and parse its expiry only after identity and fence match. | agent_commands::lane_counter_rules::lane_lease_has_custody
fn retained_lease(
    document: &Document,
    agent_id: &str,
    next_fence: u64,
) -> Result<Option<CommandLease>, CommandLedgerError> {
    let lease: CommandLease = match document.get("lease") {
        None | Some(Bson::Null) => return Ok(None),
        Some(value) => mongodb::bson::deserialize_from_bson(value.clone())
            .map_err(|_| CommandLedgerError::Corrupt)?,
    };
    if !lane_lease_has_custody(
        agent_id,
        lease.claim.agent_id.as_str(),
        lease.claim.fence,
        next_fence,
        || layer2_core::seconds_from_rfc3339(&lease.expires_at).is_some(),
    ) {
        return Err(CommandLedgerError::Corrupt);
    }
    Ok(Some(lease))
}

// formal: blocked — Encode the lane's original counters and lease. | BSON and Serde | cma_kit_mongo::integer::signed_value decides which counts fit, in the crate that owns the encoding. | lane_settlement::lane_fields_refuse_a_counter_outside_the_signed_range
pub fn fields(lane: &CommandLane) -> Result<Document, CommandLedgerError> {
    Ok(doc! {
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "last_order": signed(lane.last_order, "command order").map_err(|_| CommandLedgerError::Corrupt)?,
        "next_fence": signed(lane.next_fence, "command fence").map_err(|_| CommandLedgerError::Corrupt)?,
        "lease": record_bson(&lane.lease).map_err(|_| CommandLedgerError::Corrupt)?,
    })
}

// formal: core — Require the exact stored destructive operation and its Agent status. | BSON | Decode the original lease before status and propagate the existing refusal. | agent_commands::lane_settlement_rules::allows_destructive_settlement
pub fn require_destructive_settlement(
    agent: &Document,
    op_id: &str,
) -> Result<(), CommandLedgerError> {
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
        agent
            .get_document("op_lease")
            .map_err(|_| CommandLedgerError::StaleClaim)?
            .clone(),
    )
    .map_err(|_| CommandLedgerError::Corrupt)?;
    let status: AgentStatus = mongodb::bson::deserialize_from_bson(
        agent
            .get("status")
            .ok_or(CommandLedgerError::Corrupt)?
            .clone(),
    )
    .map_err(|_| CommandLedgerError::Corrupt)?;
    if !allows_destructive_settlement(op_id, &lease.op_id, lease.op_kind, status) {
        return Err(CommandLedgerError::StaleClaim);
    }
    Ok(())
}
