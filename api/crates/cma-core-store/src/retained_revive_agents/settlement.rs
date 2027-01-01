use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::bson::Document;

use super::{
    retained_agent_settlement_marker,
    rules::{AgentPublication, SettlementLease, SettlementOperation, SettlementRequest},
};

pub type RetainedAgentPublication<'a> = AgentPublication<'a, &'a Document, &'a ActiveOpLease>;

/// A verified reopen ends the retained child operation while preserving its
/// independently allocated fence and complete operation envelope.
// formal: core — Bind the observed Agent and publication to the existing settlement rule. | Agent lease and BSON attachment | Project the exact parent or Revive predecessor and preserve the child fence. | retained_revive_agents::rules::ready_agent_settlement
pub fn ready_settlement(
    current: &Agent,
    next: &Agent,
    publication: RetainedAgentPublication<'_>,
) -> Result<Option<Document>, SandboxStoreError> {
    let request = match publication {
        RetainedAgentPublication::Revive(Some(_), id, predecessor) => Some(SettlementRequest {
            operation: SettlementOperation {
                id,
                kind: MajorOpKind::ReviveSandbox as usize,
            },
            predecessor: predecessor.map(settlement_operation),
        }),
        RetainedAgentPublication::UpdateTarget(Some(_), id)
        | RetainedAgentPublication::UpdateRollback(Some(_), id) => Some(SettlementRequest {
            operation: SettlementOperation {
                id,
                kind: MajorOpKind::UpdateSandboxImage as usize,
            },
            predecessor: None,
        }),
        _ => None,
    };
    let lease = current.operation_lease().map(|lease| SettlementLease {
        operation: settlement_operation(lease),
        fence: lease.op_fence,
    });
    retained_agent_settlement_marker(
        current.status.as_str(),
        next.status.as_str(),
        lease.as_ref(),
        request.as_ref(),
        next.revision,
    )
}

// formal: no decision — Project the operation ID and kind from the lease.
fn settlement_operation(lease: &ActiveOpLease) -> SettlementOperation<'_> {
    SettlementOperation {
        id: lease.op_id.as_str(),
        kind: lease.op_kind as usize,
    }
}
