use cma_core_store::agent_operation::{hydrate, revive_child_lease, work_pending};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{store::SandboxStoreError, AgentStatus};
use mongodb::bson::{doc, Bson};

fn revive(id: &str) -> ActiveOpLease {
    ActiveOpLease::successor(
        None,
        id.into(),
        MajorOpKind::ReviveSandbox,
        "owner".into(),
        1_000,
    )
    .unwrap()
}

#[test]
fn revive_reuses_only_the_exact_child_custody() {
    let mut agent = super::retained_decisions::agent();
    agent.hydrate_operation_fence(7);
    let parent = revive("revive");
    let live = revive_child_lease(&agent, &parent, None).unwrap();
    assert_eq!(live.op_fence, 8);
    assert_eq!(live.deadline_at_ms, 481_000);
    assert_eq!(live.lease_until_ms, 6_000);
    agent.hydrate_operation_lease(Some(live.clone()));
    assert_eq!(revive_child_lease(&agent, &parent, None), Ok(live));

    let successor = revive("successor");
    assert_eq!(
        revive_child_lease(&agent, &successor, Some(&successor)),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        revive_child_lease(&agent, &successor, Some(&parent))
            .unwrap()
            .op_fence,
        9
    );

    let mut rolling_back = parent.clone();
    rolling_back.phase = OpExecPhase::FencingRollback;
    assert_eq!(
        revive_child_lease(&agent, &rolling_back, None),
        Err(SandboxStoreError::Conflict)
    );
    agent.hydrate_operation_lease(None);
    agent.hydrate_operation_fence(i64::MAX as u64 - 1);
    assert_eq!(
        revive_child_lease(&agent, &parent, None).unwrap().op_fence,
        i64::MAX as u64
    );
    agent.hydrate_operation_fence(i64::MAX as u64);
    assert_eq!(
        revive_child_lease(&agent, &parent, None),
        Err(SandboxStoreError::Conflict)
    );

    let mut invalid_clock = parent;
    invalid_clock.deadline_at_ms = i64::MIN;
    assert_eq!(
        revive_child_lease(&super::retained_decisions::agent(), &invalid_clock, None),
        Err(SandboxStoreError::Conflict)
    );
}

#[test]
fn stored_operation_distinguishes_fence_retention_and_live_custody() {
    let mut agent = super::retained_decisions::agent();
    hydrate(&doc! { "op_lease": { "op_fence": 7_i32 } }, &mut agent).unwrap();
    assert_eq!(agent.operation_fence(), 7);
    assert_eq!(agent.operation_lease(), None);
    hydrate(&doc! { "op_lease": Bson::Null }, &mut agent).unwrap();
    assert_eq!(agent.operation_fence(), 7);
    for invalid in [Bson::Int64(0), Bson::Int32(-1), Bson::String("7".into())] {
        assert_eq!(
            hydrate(&doc! { "op_lease": { "op_fence": invalid } }, &mut agent),
            Err(SandboxStoreError::Corrupt(
                "invalid Agent operation fence".into()
            ))
        );
    }

    let mut lease = revive("revive");
    lease.op_fence = 8;
    let stored = mongodb::bson::serialize_to_document(&lease).unwrap();
    hydrate(
        &doc! { "op_lease": stored.clone(), "agent_settled_operation": {
            "operation_id": "revive", "op_fence": 8_i32,
        } },
        &mut agent,
    )
    .unwrap();
    assert_eq!(agent.operation_fence(), 8);
    assert_eq!(agent.operation_lease(), None);
    hydrate(
        &doc! { "op_lease": stored, "agent_settled_operation": {
            "operation_id": "revive", "op_fence": 7_i64,
        } },
        &mut agent,
    )
    .unwrap();
    assert_eq!(agent.operation_lease(), Some(&lease));
}

#[test]
fn pending_work_uses_agent_status_and_skill_origin() {
    use layer2_core::sandbox::AgentSkillInstallStatus;

    let mut agent = super::retained_decisions::agent();
    for status in [
        AgentStatus::Starting,
        AgentStatus::Stopping,
        AgentStatus::Restarting,
        AgentStatus::Deleting,
    ] {
        agent.status = status;
        assert!(work_pending(&agent));
    }
    for status in [
        AgentStatus::Ready,
        AgentStatus::Paused,
        AgentStatus::Deleted,
    ] {
        agent.status = status;
        assert!(!work_pending(&agent));
    }
    agent.status = AgentStatus::Ready;
    let mut stored_skill = doc! {
        "reference": {"source": "ornn", "id": "research", "version": "1.0"},
        "status": "pending",
    };
    agent.work.live_skills =
        vec![mongodb::bson::deserialize_from_document(stored_skill.clone()).unwrap()];
    assert!(!work_pending(&agent));
    stored_skill.insert(
        "origin",
        doc! {"operation_id": "install", "originating_fence": 7_i64},
    );
    agent.work.live_skills = vec![mongodb::bson::deserialize_from_document(stored_skill).unwrap()];
    assert!(work_pending(&agent));
    agent.status = AgentStatus::Paused;
    assert!(!work_pending(&agent));
    agent.status = AgentStatus::Ready;
    agent.work.live_skills[0].status = AgentSkillInstallStatus::Failed;
    assert!(!work_pending(&agent));
}
