use std::collections::BTreeMap;

use crate::sandbox::{AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentOperationKind};

use super::*;

/// One authority snapshot and a private command result, including lookup errors.
pub type ReceiptSnapshotRead<'a> = futures_util::future::BoxFuture<
    'a,
    Result<
        (
            crate::resource_access::ResourceAccessSnapshot,
            Result<crate::sandbox::agent_observation::ObservedCommand, CommandLedgerError>,
        ),
        crate::resource_access::ResourceAccessStoreError,
    >,
>;

/// A response's safe durable acceptance state. Personal callers may also read
/// their submitted metadata; recipient history keeps that metadata private.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AgentResponseReading {
    #[serde(skip)]
    pub output_binding: Option<CommandOutputBinding>,
    pub deferred_failure_detail: Option<String>,
    pub command: CommandStatusView,
    pub metadata: BTreeMap<String, String>,
}

/// Original command coordinates required by a capture supplying turn output.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CommandOutputBinding {
    pub agent_id: crate::AgentId,
    pub command_id: crate::ids::AgentCommandId,
    pub operation_sequence: u64,
    pub turn_sequence: u64,
    pub fenced_at: String,
    pub operation: AgentOperationKind,
}

impl CommandOutputBinding {
    pub fn from_record(record: &AdmittedAgentCommand) -> Option<Self> {
        let dispatch = record.work.dispatch.as_ref()?;
        Some(Self {
            agent_id: dispatch.claim.agent_id.clone(),
            command_id: dispatch.claim.command_id.clone(),
            operation_sequence: dispatch.operation_sequence,
            turn_sequence: dispatch.turn_sequence,
            fenced_at: dispatch.fenced_at.clone(),
            operation: record.receipt.envelope.command.kind(),
        })
    }

    pub fn verify(
        &self,
        fence: Option<&AgentLogEntry>,
        turn: Option<&AgentLogEntry>,
    ) -> Result<(), crate::sandbox::store::SandboxStoreError> {
        let origin = format!("command:{}", self.command_id);
        if fence.is_some_and(|fence| {
            fence.agent_id == self.agent_id
                && fence.seq == self.operation_sequence
                && fence.appended_at == self.fenced_at
                && fence.kind == AgentLogKind::OperationDeliveryChanged {
                    operation_sequence: self.operation_sequence,
                    operation: self.operation,
                    state: AgentOperationDelivery::DispatchFenced,
                }
        }) && turn.is_some_and(|turn| {
            turn.agent_id == self.agent_id
                && turn.seq == self.turn_sequence
                && matches!(&turn.kind, AgentLogKind::TurnStarted { turn_sequence, origin_key, .. }
                    if *turn_sequence == self.turn_sequence && origin_key.as_deref() == Some(&origin))
        }) {
            Ok(())
        } else {
            Err(crate::sandbox::store::SandboxStoreError::CommandOutputMismatch)
        }
    }
}
