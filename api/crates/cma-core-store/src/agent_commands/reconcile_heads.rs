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

use super::command_row_rules::{
    command_optional_unsigned, reconcile_agent_id, reconcile_sandbox_identity,
    reconcile_working_without_approval, ReconcileApprovalPolicy,
};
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

// formal: core — Read a nonnegative value from either retained BSON integer width. | BSON | Read the original numeric variant, then apply cma_kit_mongo::integer::unsigned_value. | agent_commands::command_row_rules::command_integer
fn unsigned(value: &Bson) -> Option<u64> {
    super::records::integer(value).and_then(cma_kit_mongo::integer::unsigned_value)
}

// ConversationState omits absent options when serializing a stored Agent.
// formal: core — Keep missing and explicit null values absent and refuse malformed present values. | BSON | Project absence and use the same unsigned conversion for present values. | agent_commands::command_row_rules::command_optional_unsigned
fn optional_unsigned(value: Option<&Bson>) -> Option<Option<u64>> {
    let present = match value {
        None | Some(Bson::Null) => None,
        Some(value) => Some(unsigned(value)),
    };
    command_optional_unsigned(present)
}

// formal: core — Decode an exact Agent head and withhold unbound Sandbox hints. | BSON and AgentStatus | Check the Agent ID, stored parent/shard mirrors and typed conversation observations. | agent_commands::command_row_rules::reconcile_sandbox_identity
fn decode(row: &Document) -> Option<CommandReconcileHead> {
    cma_kit_mongo::require_version(row, DOCUMENT_SCHEMA_VERSION).ok()?;
    let agent_id = reconcile_agent_id(row.get_str("_id").ok()?)?;
    let status: AgentStatus =
        mongodb::bson::deserialize_from_bson(row.get("status")?.clone()).ok()?;
    let record = row.get_document("record").ok()?;
    let conversation = record.get_document("conversation").ok()?;
    Some(CommandReconcileHead {
        agent_id: AgentId(agent_id.into()),
        sandbox_id: reconcile_sandbox_identity(
            row.get_str("sandbox_id").ok(),
            record.get_str("sandbox_id").ok(),
            row.get("shard_id").and_then(unsigned),
            layer2_core::sandbox_shard_id,
        )
        .map(|id| layer2_core::SandboxId(id.to_owned())),
        last_seq: unsigned(conversation.get("last_seq")?)?,
        status,
        working_without_approval: reconcile_working_without_approval(
            status == AgentStatus::Working,
            match conversation.get("turn_timeout") {
                None | Some(Bson::Null) => ReconcileApprovalPolicy::Absent,
                Some(Bson::Document(policy)) => ReconcileApprovalPolicy::Policy {
                    approval_present: policy.contains_key("approval"),
                },
                _ => ReconcileApprovalPolicy::Malformed,
            },
        ),
        runtime_generation: optional_unsigned(conversation.get("runtime_generation"))?,
        active_turn: optional_unsigned(conversation.get("active_turn"))?,
    })
}

#[cfg(test)]
#[path = "reconcile_heads_tests.rs"]
mod tests;
