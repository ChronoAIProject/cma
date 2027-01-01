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
