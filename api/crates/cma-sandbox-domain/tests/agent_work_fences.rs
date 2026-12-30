use cma_sandbox_domain::agent_work::AgentWorkState;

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
