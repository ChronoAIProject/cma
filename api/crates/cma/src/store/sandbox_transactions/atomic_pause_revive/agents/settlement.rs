use super::{conflict, corrupt, signed, RetainedAgentPublication};
use crate::store::sandbox_transactions::ApplyError;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::{Agent, AgentStatus};
use mongodb::bson::{doc, Document};

/// A verified reopen ends the retained child operation while preserving its
/// independently allocated fence and complete operation envelope.
pub(super) fn ready_settlement(
    current: &Agent,
    next: &Agent,
    publication: RetainedAgentPublication<'_>,
) -> Result<Option<Document>, ApplyError> {
    if next.status != AgentStatus::Ready || publication.attachment().flatten().is_none() {
        return Ok(None);
    }
    let lease = current.operation_lease().ok_or_else(conflict)?;
    let retained = match publication {
        RetainedAgentPublication::Revive(_) => matches!(
            lease.op_kind,
            MajorOpKind::PauseSandbox | MajorOpKind::ReviveSandbox
        ),
        RetainedAgentPublication::UpdateTarget(_) | RetainedAgentPublication::UpdateRollback(_) => {
            lease.op_kind == MajorOpKind::UpdateSandboxImage
        }
        _ => false,
    };
    if !retained || current.status != AgentStatus::Paused || lease.op_fence == 0 {
        return Err(conflict());
    }
    Ok(Some(doc! {
        "operation_id": &lease.op_id,
        "op_fence": signed(lease.op_fence, "Agent fence").map_err(corrupt)?,
        "observation_generation": signed(next.revision, "Agent revision").map_err(corrupt)?,
    }))
}
