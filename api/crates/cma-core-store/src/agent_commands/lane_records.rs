use layer2_core::sandbox::agent_io::{CommandLane, CommandLedgerError};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::AgentStatus;
use mongodb::bson::{doc, Bson, Document};

use cma_kit_mongo::{record_bson, require_version, signed};

use super::lane_counter_rules::{
    invalid_lane_counters, lane_counters, lane_lease_has_custody, lane_scope_matches,
    StoredLaneFence,
};
use super::lane_settlement_rules::allows_destructive_settlement;
use crate::DOCUMENT_SCHEMA_VERSION;

// formal: core — Report any nonpositive stored Int64 counter. | BSON | Observe the two original Int64 fields without coercing their BSON types. | lane_counter_rules::invalid_lane_counters_rule
pub fn invalid_counters(document: &Document) -> bool {
    invalid_lane_counters(
        document.get_i64("last_order").ok(),
        document.get_i64("next_fence").ok(),
    )
}

// formal: core — Decode the exact command lane and retain only its valid lease. | BSON and RFC3339 | Preserve schema and Agent identity checks, then validate counters and the exact retained lease. | lane_counter_rules::lane_scope_rule | lane_counter_rules::lane_counters_rule | lane_counter_rules::lane_lease_custody_rule
pub fn read(document: &Document, agent_id: &str) -> Result<CommandLane, CommandLedgerError> {
    require_version(document, DOCUMENT_SCHEMA_VERSION).map_err(|_| CommandLedgerError::Corrupt)?;
    if !lane_scope_matches(agent_id, document.get_str("_id").ok()) {
        return Err(CommandLedgerError::Corrupt);
    }
    let last_order = document
        .get_i64("last_order")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let stored_fence = match document.get("next_fence") {
        None => StoredLaneFence::Missing,
        Some(Bson::Int64(value)) => StoredLaneFence::Signed(*value),
        _ => StoredLaneFence::Invalid,
    };
    let (last_order, next_fence) =
        lane_counters(last_order, stored_fence).ok_or(CommandLedgerError::Corrupt)?;
    let lease = match document.get("lease") {
        None | Some(Bson::Null) => None,
        Some(value) => Some(
            mongodb::bson::deserialize_from_bson::<layer2_core::sandbox::agent_io::CommandLease>(
                value.clone(),
            )
            .map_err(|_| CommandLedgerError::Corrupt)?,
        ),
    };
    if lease.as_ref().is_some_and(|lease| {
        !lane_lease_has_custody(
            agent_id,
            lease.claim.agent_id.as_str(),
            lease.claim.fence,
            next_fence,
            || layer2_core::seconds_from_rfc3339(&lease.expires_at).is_some(),
        )
    }) {
        return Err(CommandLedgerError::Corrupt);
    }
    Ok(CommandLane {
        last_order,
        next_fence,
        lease,
    })
}

// formal: core — Encode the lane's original counters and lease. | BSON and Serde | Convert both original unsigned counts using the signed BSON boundary and serialize the same lease. | cma_kit_mongo::integer::signed_value | cma_kit_mongo::bson_values::rules::finish_record_serialization
pub fn fields(lane: &CommandLane) -> Result<Document, CommandLedgerError> {
    Ok(doc! {
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "last_order": signed(lane.last_order, "command order").map_err(|_| CommandLedgerError::Corrupt)?,
        "next_fence": signed(lane.next_fence, "command fence").map_err(|_| CommandLedgerError::Corrupt)?,
        "lease": record_bson(&lane.lease).map_err(|_| CommandLedgerError::Corrupt)?,
    })
}

// formal: core — Require the exact stored destructive operation and its Agent status. | BSON | Decode the original lease before status and propagate the existing refusal. | lane_settlement_rules::destructive_lane_settlement_rule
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
