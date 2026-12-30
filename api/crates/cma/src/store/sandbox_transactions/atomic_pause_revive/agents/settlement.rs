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
        RetainedAgentPublication::Revive(_, operation_id, predecessor) => {
            (lease.op_kind == MajorOpKind::ReviveSandbox && lease.op_id == operation_id)
                || predecessor.is_some_and(|predecessor| {
                    predecessor.op_id == lease.op_id && predecessor.op_kind == lease.op_kind
                })
        }
        RetainedAgentPublication::UpdateTarget(_, operation_id)
        | RetainedAgentPublication::UpdateRollback(_, operation_id) => {
            lease.op_kind == MajorOpKind::UpdateSandboxImage && lease.op_id == operation_id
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

#[cfg(test)]
#[test]
fn ready_settlement_requires_exact_parent_operation_identity() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};
    use layer2_core::sandbox::lifecycle::ActiveOpLease;
    use layer2_core::sandbox::store::SandboxStoreError;

    let parent = active_sandbox("sbx_retained_settlement");
    let ready = ready_agent(&parent, "agt_retained_settlement");
    let mut paused = ready.clone();
    paused.status = AgentStatus::Paused;
    let attachment = doc! {"version": 1_i64};
    for kind in [
        MajorOpKind::PauseSandbox,
        MajorOpKind::UpdateSandboxImage,
        MajorOpKind::ReviveSandbox,
    ] {
        let mut lease =
            ActiveOpLease::successor(None, "exact-operation".into(), kind, "member".into(), 1_000)
                .unwrap();
        let predecessor = lease.clone();
        lease.op_fence = 18;
        paused.hydrate_operation_lease(Some(lease.clone()));
        let publication = match kind {
            MajorOpKind::PauseSandbox => {
                RetainedAgentPublication::Revive(Some(&attachment), "revive", Some(&predecessor))
            }
            MajorOpKind::ReviveSandbox => {
                RetainedAgentPublication::Revive(Some(&attachment), "exact-operation", None)
            }
            MajorOpKind::UpdateSandboxImage => {
                RetainedAgentPublication::UpdateRollback(Some(&attachment), "exact-operation")
            }
            _ => unreachable!(),
        };
        let expected = doc! {"operation_id": "exact-operation", "op_fence": 18_i64, "observation_generation": i64::try_from(ready.revision).unwrap()};
        assert_eq!(
            ready_settlement(&paused, &ready, publication)
                .ok()
                .flatten(),
            Some(expected)
        );
        let without_attachment = RetainedAgentPublication::Revive(None, "unrelated", None);
        assert!(ready_settlement(&paused, &ready, without_attachment)
            .unwrap()
            .is_none());
        assert!(ready_settlement(&paused, &paused, publication)
            .unwrap()
            .is_none());
        let mut without_fence = lease.clone();
        without_fence.op_fence = 0;
        paused.hydrate_operation_lease(Some(without_fence));
        assert!(matches!(
            ready_settlement(&paused, &ready, publication),
            Err(ApplyError::Domain(SandboxStoreError::Conflict)),
        ));
        lease.op_id = "other-operation".into();
        paused.hydrate_operation_lease(Some(lease));
        assert!(ready_settlement(&paused, &ready, publication).is_err());
    }
}
