//! Narrow, nontransactional hints. Malformed rows are deliberately absent so
//! only the complete reconciliation path can diagnose or change their state.
use futures_util::{TryStream, TryStreamExt};
use layer2_core::sandbox::agent_io::{
    CommandLedgerError, CommandReconcileHead, MAX_COMMAND_RECONCILE_HEADS,
};
use layer2_core::sandbox::AgentStatus;
use layer2_core::AgentId;
use mongodb::{
    bson::{doc, Bson, Document},
    error::Error,
    Collection,
};
use std::time::Duration;

pub(crate) mod rules;

use rules::{
    coordinate, head_identity, optional_coordinate, placement_parent, plan_head_scan,
    working_without_approval, ApprovalField, HeadScan, StoredCoordinate,
};

// formal: core — Execute the bounded scan plan against the caller's Agent collection. | rules::plan_head_scan
pub async fn read(
    agents: &Collection<Document>,
    ids: &[AgentId],
    schema_version: i64,
) -> Result<Vec<CommandReconcileHead>, CommandLedgerError> {
    read_with(ids, schema_version, async |ids| {
        agents
            .find(doc! { "_id": { "$in": ids.iter().map(AgentId::as_str).collect::<Vec<_>>() } })
            .projection(doc! { "status": 1, "document_schema_version": 1,
            "sandbox_id": 1, "record.sandbox_id": 1, "shard_id": 1,
            "record.conversation.last_seq": 1, "record.conversation.runtime_generation": 1,
            "record.conversation.active_turn": 1, "record.conversation.turn_timeout.approval": 1 })
            .limit(MAX_COMMAND_RECONCILE_HEADS as i64)
            .max_time(Duration::from_millis(500))
            .await
    })
    .await
}

// formal: core — Apply the scan decision before calling the async MongoDB port and read each cursor row in order. | rules::plan_head_scan
async fn read_with<S: TryStream<Ok = Document, Error = Error>>(
    ids: &[AgentId],
    schema_version: i64,
    find: impl AsyncFnOnce(&[AgentId]) -> Result<S, Error>,
) -> Result<Vec<CommandReconcileHead>, CommandLedgerError> {
    match plan_head_scan(ids.len(), MAX_COMMAND_RECONCILE_HEADS) {
        HeadScan::Empty => return Ok(Vec::new()),
        HeadScan::TooMany => return Err(CommandLedgerError::Invalid),
        HeadScan::Read => {}
    }
    let cursor = find(ids)
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    futures_util::pin_mut!(cursor);
    let mut heads = Vec::new();
    while let Some(row) = cursor
        .try_next()
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?
    {
        if let Some(head) = decode(&row, schema_version) {
            heads.push(head);
        }
    }
    Ok(heads)
}

// formal: no decision — Project the two BSON signed integer variants to a common representation.
pub(crate) fn bson_integer(value: Option<&Bson>) -> Option<i64> {
    match value {
        Some(Bson::Int32(value)) => Some(i64::from(*value)),
        Some(Bson::Int64(value)) => Some(*value),
        _ => None,
    }
}

// formal: core — Preserve missing and null fields and validate the coordinate after reading its BSON variant. | rules::optional_coordinate
fn decode_optional_coordinate(value: Option<&Bson>) -> Option<Option<u64>> {
    let stored = match value {
        None | Some(Bson::Null) => StoredCoordinate::Absent,
        Some(value) => {
            bson_integer(Some(value)).map_or(StoredCoordinate::Invalid, StoredCoordinate::Integer)
        }
    };
    optional_coordinate(stored)
}

// formal: core — Read the BSON identity and scheduling fields, then apply the checked hint decisions. | rules::head_identity
fn decode(row: &Document, schema_version: i64) -> Option<CommandReconcileHead> {
    let agent_id = head_identity(
        row.get_str("_id").ok()?,
        bson_integer(row.get("document_schema_version")),
        schema_version,
    )?;
    let status: AgentStatus =
        mongodb::bson::deserialize_from_bson(row.get("status")?.clone()).ok()?;
    let record = row.get_document("record").ok()?;
    let conversation = record.get_document("conversation").ok()?;
    let sandbox_id = row.get_str("sandbox_id").ok().and_then(|id| {
        placement_parent(
            id,
            record.get_str("sandbox_id").ok(),
            coordinate(bson_integer(row.get("shard_id"))),
            u64::from(layer2_core::sandbox_shard_id(id)),
        )
    });
    let approval = match conversation.get("turn_timeout") {
        None | Some(Bson::Null) => ApprovalField::Absent,
        Some(Bson::Document(policy)) if policy.contains_key("approval") => ApprovalField::Present,
        Some(Bson::Document(_)) => ApprovalField::Absent,
        _ => ApprovalField::Invalid,
    };
    Some(CommandReconcileHead {
        agent_id: AgentId(agent_id.into()),
        sandbox_id: sandbox_id.map(|id| layer2_core::SandboxId(id.to_owned())),
        last_seq: coordinate(bson_integer(conversation.get("last_seq")))?,
        status,
        working_without_approval: working_without_approval(
            status == AgentStatus::Working,
            approval,
        ),
        runtime_generation: decode_optional_coordinate(conversation.get("runtime_generation"))?,
        active_turn: decode_optional_coordinate(conversation.get("active_turn"))?,
    })
}

#[cfg(test)]
mod tests;
