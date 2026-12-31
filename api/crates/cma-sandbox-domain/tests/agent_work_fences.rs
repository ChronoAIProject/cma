use cma_sandbox_domain::agent_work::{
    same_resolved_agent_skill, AgentWorkState, ResolvedAgentSkill,
};

const AT: &str = "2026-01-02T03:04:05Z";

#[test]
fn stored_operation_fence_is_monotone() {
    let mut work = AgentWorkState::settled(AT.into());
    assert_eq!(work.operation_fence(), 0);
    work.hydrate_operation_fence(17);
    assert_eq!(work.operation_fence(), 17);
    work.hydrate_operation_fence(3);
    work.hydrate_operation_fence(17);
    assert_eq!(work.operation_fence(), 17);
    work.hydrate_operation_fence(u64::MAX);
    assert_eq!(work.operation_fence(), u64::MAX);
}

#[test]
fn control_fence_preserves_all_three_lower_bounds() {
    let mut work = AgentWorkState::settled(AT.into());
    work.hydrate_operation_fence(17);
    assert_eq!(work.control_fence(12), Some(18));
    assert_eq!(work.control_fence(24), Some(24));
    work.next_fence = 30;
    assert_eq!(work.control_fence(24), Some(30));
    assert_eq!(work.control_fence(i64::MAX as u64), None);
    work.next_fence = 0;
    assert_eq!(work.control_fence(24), None);
    work.next_fence = 1;
    work.hydrate_operation_fence(i64::MAX as u64 - 2);
    assert_eq!(work.control_fence(0), Some(i64::MAX as u64 - 1));
    work.hydrate_operation_fence(i64::MAX as u64 - 1);
    assert_eq!(work.control_fence(0), None);
    work.hydrate_operation_fence(u64::MAX);
    assert_eq!(work.control_fence(0), None);
}

#[test]
fn retained_skill_preserves_name_and_archive() {
    let without_name = serde_json::json!({
        "source": "ornn", "id": "skill", "version": "1", "archive_sha256": "a".repeat(64),
    });
    let original: ResolvedAgentSkill = serde_json::from_value(without_name.clone()).unwrap();
    assert!(same_resolved_agent_skill(&original, &original));
    assert_eq!(serde_json::to_value(&original).unwrap(), without_name);
    let mut changed = original.clone();
    changed.name = Some(String::new());
    assert_ne!(original, changed);
    assert_eq!(serde_json::to_value(&changed).unwrap()["name"], "");
    let mut changed = original.clone();
    changed.id.0.push_str("-replacement");
    assert_ne!(original, changed);
    let mut changed = original.clone();
    changed.version = "2".into();
    assert_ne!(original, changed);
    let mut changed = original.clone();
    changed.archive_sha256 = "b".repeat(64);
    assert_ne!(original, changed);
    let mut unknown = without_name;
    unknown["unexpected"] = true.into();
    assert!(serde_json::from_value::<ResolvedAgentSkill>(unknown).is_err());
}

#[test]
fn settlement_keeps_retained_evidence_and_fences() {
    use cma_sandbox_domain::agent_work::{AgentCleanupDebt, AgentEffect, AgentWorkLease, AgentWorkReceipt};
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};

    let mut work = AgentWorkState::settled(AT.into());
    work.attempts = 3;
    work.cleanup_not_before = Some(AT.into());
    work.lease = Some(AgentWorkLease { holder: "skills".into(), fence: 5, expires_at: AT.into() });
    let op = ActiveOpLease::successor(None, "start".into(), MajorOpKind::StartAgent, "worker".into(), 10)
        .unwrap();
    let fence = op.op_fence;
    work.hydrate_operation_lease(Some(op));
    work.next_fence = 9;
    work.pre_restart_command_order = Some(4);
    work.warm_conversation_id = Some("retained".into());
    work.cleanup_debt.push(AgentCleanupDebt::open("open".into(), "a".repeat(64)));
    work.receipts.push(AgentWorkReceipt {
        effect: AgentEffect::AddWorktree,
        operation_id: "creation".into(),
        request_sha256: "b".repeat(64),
        completed_at: AT.into(),
    });

    let settled_at = "2026-01-02T03:05:00Z";
    let mut expected = work.clone();
    expected.ready_at = settled_at.into();
    expected.attempts = 0;
    expected.lease = None;
    expected.cleanup_not_before = None;
    expected.hydrate_operation_lease(None);

    work.settle(settled_at.into());
    assert_eq!(work, expected);
    assert_eq!(work.operation_fence(), fence);
    assert!(work.operation_lease().is_none());
}
