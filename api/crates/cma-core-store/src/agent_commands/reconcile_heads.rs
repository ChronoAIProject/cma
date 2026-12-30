//! Narrow, nontransactional hints. Malformed rows are deliberately absent so
//! only the complete reconciliation path can diagnose or change their state.
use futures_util::TryStreamExt;
use layer2_core::sandbox::agent_io::{
    CommandLedgerError, CommandReconcileHead, MAX_COMMAND_RECONCILE_HEADS,
};
use layer2_core::sandbox::AgentStatus;
use layer2_core::AgentId;
use mongodb::bson::{doc, Bson, Document};
use std::time::Duration;

use super::reconcile_head_lookup::{reconcile_head_lookup, HeadLookup};
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

impl CoreStore {
    // formal: blocked — Read and decode the bounded reconcile projection. | MongoDB cursor and BSON Document | reconcile_head_lookup decides admission before the read. | reconcile_head_lookup::reconcile_head_lookup_preserves_empty_and_cap
    pub async fn read_command_reconcile_heads(
        &self,
        ids: &[AgentId],
    ) -> Result<Vec<CommandReconcileHead>, CommandLedgerError> {
        match reconcile_head_lookup(ids.len(), MAX_COMMAND_RECONCILE_HEADS) {
            HeadLookup::Reject => return Err(CommandLedgerError::Invalid),
            HeadLookup::Empty => return Ok(Vec::new()),
            HeadLookup::Read => {}
        }
        let agents = self.agents();
        let mut cursor = agents
            .find(doc! { "_id": { "$in": ids.iter().map(AgentId::as_str).collect::<Vec<_>>() } })
            .projection(doc! { "status": 1, "document_schema_version": 1,
            "sandbox_id": 1, "record.sandbox_id": 1, "shard_id": 1,
            "record.conversation.last_seq": 1, "record.conversation.runtime_generation": 1,
            "record.conversation.active_turn": 1, "record.conversation.turn_timeout.approval": 1 })
            .limit(MAX_COMMAND_RECONCILE_HEADS as i64)
            .max_time(Duration::from_millis(500))
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let mut heads = Vec::new();
        while let Some(row) = cursor
            .try_next()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
        {
            if let Some(head) = decode(&row) {
                heads.push(head);
            }
        }
        Ok(heads)
    }
}

fn unsigned(value: &Bson) -> Option<u64> {
    match value {
        Bson::Int32(value) => u64::try_from(*value).ok(),
        Bson::Int64(value) => u64::try_from(*value).ok(),
        _ => None,
    }
}

// ConversationState omits absent options when serializing a stored Agent.
fn optional_unsigned(value: Option<&Bson>) -> Option<Option<u64>> {
    match value {
        None | Some(Bson::Null) => Some(None),
        Some(value) => unsigned(value).map(Some),
    }
}

fn decode(row: &Document) -> Option<CommandReconcileHead> {
    cma_kit_mongo::require_version(row, DOCUMENT_SCHEMA_VERSION).ok()?;
    let agent_id = row.get_str("_id").ok()?;
    if agent_id.is_empty() {
        return None;
    }
    let status: AgentStatus =
        mongodb::bson::deserialize_from_bson(row.get("status")?.clone()).ok()?;
    let conversation = row
        .get_document("record")
        .ok()?
        .get_document("conversation")
        .ok()?;
    Some(CommandReconcileHead {
        agent_id: AgentId(agent_id.into()),
        sandbox_id: row
            .get_str("sandbox_id")
            .ok()
            .filter(|id| {
                !id.is_empty()
                    && row
                        .get_document("record")
                        .ok()
                        .and_then(|record| record.get_str("sandbox_id").ok())
                        == Some(*id)
                    && row.get("shard_id").and_then(unsigned)
                        == Some(u64::from(layer2_core::sandbox_shard_id(id)))
            })
            .map(|id| layer2_core::SandboxId(id.to_owned())),
        last_seq: unsigned(conversation.get("last_seq")?)?,
        status,
        working_without_approval: status == AgentStatus::Working
            && match conversation.get("turn_timeout") {
                None | Some(Bson::Null) => true,
                Some(Bson::Document(policy)) => !policy.contains_key("approval"),
                _ => false,
            },
        runtime_generation: optional_unsigned(conversation.get("runtime_generation"))?,
        active_turn: optional_unsigned(conversation.get("active_turn"))?,
    })
}

#[cfg(test)]
#[path = "reconcile_heads_tests.rs"]
mod tests;
