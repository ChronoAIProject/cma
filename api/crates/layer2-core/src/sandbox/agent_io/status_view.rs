//! Shared command receipt views until the remaining admission receivers move.
use crate::{AgentId, ids::{AgentCommandId, AgentResponseId}, sandbox::AgentOperationDelivery};

use cma_sandbox_domain::agent_operation_delivery::{CommandDeliverySource, command_delivery_source};

use super::{AdmittedAgentCommand, AgentResponseStatus, CommandFailureCode};

/// Safe public acceptance facts. No input, actor, owner, source reference,
/// credential/grant identifier or runtime identity is copied from the ledger.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CommandReceiptView {
    pub command_id: AgentCommandId,
    pub agent_id: AgentId,
    pub response_id: Option<AgentResponseId>,
    pub admitted_at: String,
    pub agent_order: u64,
    pub event_cursor: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CommandStatusView {
    pub receipt: CommandReceiptView,
    pub status: AgentResponseStatus,
    pub queue_deadline: String,
    pub turn_sequence: Option<u64>,
    pub observed_cursor: Option<u64>,
    pub delivery: Option<AgentOperationDelivery>,
    pub failure: Option<CommandFailureCode>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub review_required: bool,
}

/// Authorized projection boundaries from the exact admitted command. The
/// operation cursor distinguishes a control's dispatch from earlier activity
/// in the same turn, without exposing runtime or credential identities.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CommandProjectionView {
    pub status: CommandStatusView,
    pub operation_sequence: Option<u64>,
}

impl CommandStatusView {
    // formal: core — Project the public view and consult dispatch only when no delivery was observed. | cma_sandbox_domain::agent_operation_delivery::command_delivery_source
    pub fn from_record(record: &AdmittedAgentCommand) -> Self {
        let receipt = &record.receipt;
        Self {
            receipt: CommandReceiptView {
                command_id: receipt.envelope.command_id.clone(),
                agent_id: receipt.envelope.agent_id.clone(),
                response_id: receipt.response_id.clone(),
                admitted_at: receipt.admitted_at.clone(),
                agent_order: receipt.agent_order,
                event_cursor: receipt.event_cursor,
            },
            status: record.status,
            queue_deadline: record.queue_deadline.clone(),
            turn_sequence: record
                .work
                .dispatch
                .as_ref()
                .map(|dispatch| dispatch.turn_sequence),
            observed_cursor: record
                .work
                .observation
                .as_ref()
                .map(|observation| observation.event_cursor),
            delivery: match command_delivery_source(
                record.work.observation.as_ref().map(|observation| observation.delivery),
            ) {
                CommandDeliverySource::Observed(delivery) => Some(delivery),
                CommandDeliverySource::ReadDispatch =>
                    record.work.dispatch.as_ref().map(|dispatch| dispatch.delivery),
            },
            failure: record.work.failure.as_ref().map(|failure| failure.code),
            review_required: false,
        }
    }
}
