use std::time::{Duration, SystemTime};

use cma_sandbox_ops::agent_worker::{
    cleanup_retry::same_cleanup_claim,
    cleanup_retry_rules::{admits_numbered_cleanup, CleanupIntent},
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    AgentStatus,
};

use super::retained_agent_fixture::agent_fixture;

#[test]
fn cleanup_only_accepts_the_same_executing_intent() {
    assert!(admits_numbered_cleanup(
        CleanupIntent::Stop,
        CleanupIntent::Stop,
        true
    ));
    assert!(admits_numbered_cleanup(
        CleanupIntent::Delete,
        CleanupIntent::Delete,
        true
    ));
    assert!(!admits_numbered_cleanup(
        CleanupIntent::Stop,
        CleanupIntent::Delete,
        true
    ));
    assert!(!admits_numbered_cleanup(
        CleanupIntent::Stop,
        CleanupIntent::Stop,
        false
    ));
    assert!(!admits_numbered_cleanup(
        CleanupIntent::Other,
        CleanupIntent::Other,
        true
    ));
}

#[test]
fn cleanup_refuses_the_expiry_boundary_and_a_displaced_claim() {
    let mut claimed = agent_fixture();
    claimed.status = AgentStatus::Stopping;
    let mut lease = ActiveOpLease::successor(
        None,
        "stop".into(),
        MajorOpKind::StopAgent,
        "worker".into(),
        1,
    )
    .unwrap();
    lease.lease_until_ms = 150;
    lease.deadline_at_ms = 100;
    claimed.hydrate_operation_lease(Some(lease.clone()));
    let after_budget = SystemTime::UNIX_EPOCH + Duration::from_millis(101);
    let expiry = SystemTime::UNIX_EPOCH + Duration::from_millis(150);
    assert!(same_cleanup_claim(
        &claimed,
        &claimed,
        "worker",
        after_budget
    ));
    assert!(!same_cleanup_claim(&claimed, &claimed, "worker", expiry));
    assert!(!same_cleanup_claim(
        &claimed,
        &claimed,
        "successor",
        after_budget
    ));

    let mut current = claimed.clone();
    current.revision += 1;
    current.conversation.last_seq += 1;
    let mut renewed = lease.clone();
    renewed.lease_until_ms = 200;
    current.hydrate_operation_lease(Some(renewed.clone()));
    assert!(same_cleanup_claim(&claimed, &current, "worker", expiry));
    renewed.op_id = "successor".into();
    current.hydrate_operation_lease(Some(renewed));
    assert!(!same_cleanup_claim(&claimed, &current, "worker", expiry));
}
