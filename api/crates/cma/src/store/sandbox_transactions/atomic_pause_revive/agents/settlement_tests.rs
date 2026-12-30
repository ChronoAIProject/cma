use super::RetainedAgentPublication;
use cma_core_store::retained_revive_agents::ready_settlement;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

#[test]
fn ready_settlement_requires_exact_parent_operation_identity() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer2_core::sandbox::AgentStatus;
    use mongodb::bson::doc;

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
            Err(SandboxStoreError::Conflict),
        ));
        lease.op_id = "other-operation".into();
        paused.hydrate_operation_lease(Some(lease));
        assert!(ready_settlement(&paused, &ready, publication).is_err());
    }
}
