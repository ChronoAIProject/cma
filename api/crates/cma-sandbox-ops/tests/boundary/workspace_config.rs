use std::time::Duration;

use cma_sandbox_ops::workspace_worker::{
    config::WorkspaceWorkerConfig,
    execution::pin_workspace_execution,
    execution_rules::{scoped_workspace_claim_matches, scoped_workspace_member_matches},
};
use layer2_core::sandbox::{ProvisioningExecution, SandboxStoreError, WorkspaceWorkLease};

use super::{runtime_authority_fixture, worker_custody::workspace_fixture};

#[test]
fn worker_configuration_preserves_defaults_and_lease_order() {
    let config = WorkspaceWorkerConfig::new("worker", "test");
    assert_eq!(config.holder, "worker");
    assert_eq!(config.deployment_id, "test");
    assert_eq!(config.lease_duration, Duration::from_secs(900));
    assert_eq!(config.retry_delay, Duration::from_secs(30));
    assert_eq!(config.custody_retry_delay, Duration::from_secs(1));
    assert!(!config.renewable_work);
    assert!(!config.prepare_observations);
    assert_eq!(config.execution.command_timeout_seconds, 600);
    assert_eq!(config.execution.total_timeout_seconds, 1800);
    assert_eq!(config.execution.clone_depth, 50);
    let execution = ProvisioningExecution {
        command_timeout_seconds: 180,
        total_timeout_seconds: 400,
        clone_depth: 23,
    };
    let ordinary = config.clone().with_execution(execution);
    assert_eq!(ordinary.lease_duration, Duration::from_secs(1860));
    assert_eq!(ordinary.execution, execution);
    let renewable = ordinary.with_replicas(true).with_execution(execution);
    assert_eq!(renewable.lease_duration, Duration::from_secs(15));
    assert!(renewable.renewable_work);
    let disabled = renewable
        .with_replicas(false)
        .with_prepare_observations(true);
    assert!(!disabled.renewable_work);
    assert_eq!(disabled.lease_duration, Duration::from_secs(15));
    assert!(disabled.prepare_observations);
    assert_eq!(
        disabled.with_execution(execution).lease_duration,
        Duration::from_secs(1860)
    );
}

#[test]
fn pending_delay_preserves_subsecond_limits() {
    let mut config = WorkspaceWorkerConfig::new("worker", "test");
    config.retry_delay = Duration::from_nanos(20);
    config.custody_retry_delay = Duration::from_nanos(21);
    assert_eq!(config.pending_delay(), Duration::from_nanos(20));
    config.custody_retry_delay = Duration::from_nanos(19);
    assert_eq!(config.pending_delay(), Duration::from_nanos(19));
}

#[test]
fn first_policy_pin_preserves_original_execution_and_refuses_foreign_claim() {
    let (sandbox, _) = runtime_authority_fixture();
    let mut workspace = workspace_fixture(&sandbox);
    workspace.work.lease = Some(WorkspaceWorkLease {
        holder: "worker".into(),
        fence: 3,
        expires_at: "2026-09-05T00:00:30Z".into(),
    });
    let execution = ProvisioningExecution {
        command_timeout_seconds: 25,
        total_timeout_seconds: 80,
        clone_depth: 7,
    };
    assert!(matches!(
        pin_workspace_execution(&mut workspace, "other", execution),
        Err(SandboxStoreError::Conflict)
    ));
    assert!(workspace.work.execution.is_none());
    assert_eq!(
        pin_workspace_execution(&mut workspace, "worker", execution).unwrap(),
        Some(1)
    );
    assert_eq!(workspace.revision, 2);
    assert_eq!(workspace.work.execution, Some(execution));
    assert_eq!(
        pin_workspace_execution(&mut workspace, "other", ProvisioningExecution::default()).unwrap(),
        None
    );
    assert_eq!(workspace.work.execution, Some(execution));
    workspace.work.execution = None;
    workspace.revision = u64::MAX;
    assert!(matches!(
        pin_workspace_execution(&mut workspace, "worker", execution),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn scoped_dispatch_requires_the_same_candidate_and_member() {
    let requested = ("workspace", "sandbox");
    assert!(scoped_workspace_claim_matches(
        requested,
        requested,
        Some("worker"),
        "worker"
    ));
    assert!(!scoped_workspace_claim_matches(
        requested,
        ("workspace", "foreign"),
        Some("worker"),
        "worker"
    ));
    assert!(!scoped_workspace_claim_matches(
        requested, requested, None, "worker"
    ));
    assert!(!scoped_workspace_claim_matches(
        requested,
        requested,
        Some("worker"),
        "successor"
    ));
    assert!(scoped_workspace_member_matches("worker", "worker"));
    assert!(!scoped_workspace_member_matches("worker", "successor"));
}
