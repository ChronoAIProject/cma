use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::bson::Document;

use super::{
    retained_agent_settlement_marker,
    rules::{SettlementLease, SettlementOperation, SettlementRequest},
};

#[derive(Clone, Copy)]
pub enum RetainedAgentPublication<'a> {
    PauseAdmission,
    PauseCancellation,
    UpdateAdmission,
    Revive(Option<&'a Document>, &'a str, Option<&'a ActiveOpLease>),
    UpdateTarget(Option<&'a Document>, &'a str),
    UpdateRollback(Option<&'a Document>, &'a str),
}

impl<'a> RetainedAgentPublication<'a> {
    // formal: no decision — Return the fixed publication effect name for the variant.
    pub fn effect(self) -> &'static str {
        match self {
            Self::PauseAdmission => "pause.park_agent",
            Self::PauseCancellation => "pause.restore_agent",
            Self::UpdateAdmission => "update.park_agent",
            Self::Revive(..) => "revive.publish_agent",
            Self::UpdateTarget(..) => "update.publish_target_agent",
            Self::UpdateRollback(..) => "update.publish_rollback_agent",
        }
    }

    // formal: blocked — Carry the exact optional attachment from the publication variant. | BSON | retained_revive_agents::retained_ready_agent_settlement_encodes_only_authorized_child
    pub fn attachment(self) -> Option<Option<&'a Document>> {
        match self {
            Self::PauseAdmission | Self::PauseCancellation | Self::UpdateAdmission => None,
            Self::Revive(attachment, ..)
            | Self::UpdateTarget(attachment, _)
            | Self::UpdateRollback(attachment, _) => Some(attachment),
        }
    }
}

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
