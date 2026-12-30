//! BSON command-lane records and the destructive settlement gate.
use cma_kit_mongo::record_bson;
use layer2_core::sandbox::agent_io::{CommandLane, CommandLease, CommandLedgerError};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::AgentStatus;
use mongodb::bson::{doc, Bson, Document};

use crate::command_reconcile_heads::bson_integer;

pub(crate) mod rules;

#[cfg(verus_keep_ghost)]
include!("command_lane/client_exports_spec.rs");

// formal: core — Apply the counter diagnostic to fields accepted by Document::get_i64. | command_lane::rules::invalid_counters
pub fn diagnose_invalid_counters(document: &Document) -> bool {
    rules::invalid_counters(
        document.get_i64("last_order").ok(),
        document.get_i64("next_fence").ok(),
    )
}

// formal: core — Decode the MongoDB BSON envelope and lease, then apply the lane rules. | command_lane::rules::lane_header_matches
pub fn read(
    document: &Document,
    agent_id: &str,
    schema_version: i64,
) -> Result<CommandLane, CommandLedgerError> {
    if !rules::lane_header_matches(
        document.get_str("_id").ok(),
        agent_id,
        bson_integer(document.get("document_schema_version")),
        schema_version,
    ) {
        return Err(CommandLedgerError::Corrupt);
    }
    let last_order = document
        .get_i64("last_order")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let next_fence = match document.get("next_fence") {
        None => None,
        Some(Bson::Int64(value)) => Some(*value),
        _ => return Err(CommandLedgerError::Corrupt),
    };
    let (last_order, next_fence) =
        rules::decode_counters(last_order, next_fence).ok_or(CommandLedgerError::Corrupt)?;
    let lease: Option<CommandLease> = match document.get("lease") {
        None | Some(Bson::Null) => None,
        Some(value) => Some(
            mongodb::bson::deserialize_from_bson(value.clone())
                .map_err(|_| CommandLedgerError::Corrupt)?,
        ),
    };
    if let Some(lease) = &lease {
        if !rules::valid_lane_lease(
            rules::LaneLeaseFacts {
                retained_agent_id: lease.claim.agent_id.as_str(),
                fence: lease.claim.fence,
                expiry_valid: layer2_core::seconds_from_rfc3339(&lease.expires_at).is_some(),
            },
            agent_id,
            next_fence,
        ) {
            return Err(CommandLedgerError::Corrupt);
        }
    }
    Ok(CommandLane {
        last_order,
        next_fence,
        lease,
    })
}

// formal: core — Write the checked counters and driver's serialized lease to their original BSON keys. | command_lane::rules::encode_counters
pub fn fields(lane: &CommandLane, schema_version: i64) -> Result<Document, CommandLedgerError> {
    let (last_order, next_fence) = rules::encode_counters(lane.last_order, lane.next_fence)
        .ok_or(CommandLedgerError::Corrupt)?;
    Ok(doc! {
        "document_schema_version": schema_version,
        "last_order": last_order,
        "next_fence": next_fence,
        "lease": record_bson(&lane.lease).map_err(|_| CommandLedgerError::Corrupt)?,
    })
}

// formal: core — Read the BSON lease and Agent status before applying the destructive settlement verdict. | command_lane::rules::destructive_settlement
pub fn require_destructive_settlement(
    agent: &Document,
    op_id: &str,
) -> Result<(), CommandLedgerError> {
    let decoded = agent
        .get_document("op_lease")
        .ok()
        .map(|raw| mongodb::bson::deserialize_from_document::<ActiveOpLease>(raw.clone()));
    let lease = match &decoded {
        None => rules::SettlementLease::Missing,
        Some(Err(_)) => rules::SettlementLease::Malformed,
        Some(Ok(lease)) => rules::SettlementLease::Current {
            stored_op_id: &lease.op_id,
            kind: match lease.op_kind {
                MajorOpKind::StopAgent => rules::DestructiveKind::Stop,
                MajorOpKind::DeleteAgent
                | MajorOpKind::RemoveWorkspace
                | MajorOpKind::RetireSandbox => rules::DestructiveKind::Delete,
                _ => rules::DestructiveKind::Other,
            },
        },
    };
    let status = if matches!(lease, rules::SettlementLease::Current { .. }) {
        agent
            .get("status")
            .and_then(|value| {
                mongodb::bson::deserialize_from_bson::<AgentStatus>(value.clone()).ok()
            })
            .map(|status| match status {
                AgentStatus::Stopping => rules::SettlementStatus::Stopping,
                AgentStatus::Stopped => rules::SettlementStatus::Stopped,
                AgentStatus::Deleting => rules::SettlementStatus::Deleting,
                AgentStatus::Deleted => rules::SettlementStatus::Deleted,
                _ => rules::SettlementStatus::Other,
            })
    } else {
        None
    };
    match rules::destructive_settlement(op_id, lease, status) {
        rules::SettlementVerdict::Allowed => Ok(()),
        rules::SettlementVerdict::Stale => Err(CommandLedgerError::StaleClaim),
        rules::SettlementVerdict::Corrupt => Err(CommandLedgerError::Corrupt),
    }
}
