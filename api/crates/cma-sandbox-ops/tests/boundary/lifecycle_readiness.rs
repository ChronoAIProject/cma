use cma_sandbox_ops::lifecycle_readiness_rules::*;

#[test]
fn lifecycle_takeover_retry_rule() {
    assert_eq!(lifecycle_takeover_retry(0, true), Some(100));
    assert_eq!(lifecycle_takeover_retry(1, true), Some(250));
    assert_eq!(lifecycle_takeover_retry(2, true), None);
    assert_eq!(lifecycle_takeover_retry(0, false), None);
}
#[test]
fn lifecycle_readiness_delay_rule() {
    assert_eq!(lifecycle_readiness_delay(0), 25);
    assert_eq!(lifecycle_readiness_delay(2), 25);
    assert_eq!(lifecycle_readiness_delay(3), 100);
    assert_eq!(lifecycle_readiness_delay(9), 100);
    assert_eq!(lifecycle_readiness_delay(10), 500);
    assert_eq!(lifecycle_readiness_delay(u64::MAX), 500);
}
#[test]
fn lifecycle_public_allocation_rule() {
    assert!(lifecycle_public_allocation(true, true, true));
    assert!(!lifecycle_public_allocation(false, true, true));
    assert!(!lifecycle_public_allocation(true, false, true));
    assert!(!lifecycle_public_allocation(true, true, false));
}
#[test]
fn lifecycle_public_initial_rule() {
    assert!(lifecycle_public_initial(true, false, true));
    assert!(!lifecycle_public_initial(true, true, true));
    assert!(!lifecycle_public_initial(false, false, true));
    assert!(!lifecycle_public_initial(true, false, false));
}
#[test]
fn lifecycle_parent_readiness_rule() {
    assert_eq!(
        lifecycle_parent_readiness(true, Some(true)),
        ParentReadiness::Ready
    );
    assert_eq!(
        lifecycle_parent_readiness(true, Some(false)),
        ParentReadiness::Pending
    );
    assert_eq!(
        lifecycle_parent_readiness(true, None),
        ParentReadiness::List
    );
    assert_eq!(
        lifecycle_parent_readiness(false, Some(true)),
        ParentReadiness::Pending
    );
    assert_eq!(
        lifecycle_parent_readiness(false, None),
        ParentReadiness::Pending
    );
}
#[test]
fn lifecycle_commit_rule() {
    assert!(lifecycle_commit(
        b"0123456789abcdefABCDEF0123456789abcdefAB"
    ));
    assert!(lifecycle_commit(&[b'A'; 64]));
    assert!(!lifecycle_commit(&[b'G'; 40]));
    assert!(!lifecycle_commit(&[b'a'; 39]));
    assert!(!lifecycle_commit(&[b'a'; 65]));
}

#[tokio::test(start_paused = true)]
async fn takeover_scan_retries_only_temporary_failure() {
    use cma_sandbox_ops::lifecycle_takeover::scan_with_retry;
    use layer2_core::StoreError;
    use std::{future::ready, time::Duration};
    use tokio::time::Instant;

    let beginning = Instant::now();
    let mut observed = Vec::new();
    let result = scan_with_retry(|| {
        observed.push(beginning.elapsed());
        ready(match observed.len() {
            1 => Err(StoreError::Unavailable("initial read".into())),
            2 => Err(StoreError::Malformed("invalid custody record".into())),
            _ => Ok(()),
        })
    })
    .await;

    assert!(
        matches!(result, Err(StoreError::Malformed(detail)) if detail == "invalid custody record")
    );
    assert_eq!(observed, [Duration::ZERO, Duration::from_millis(100)]);
}

#[test]
fn workspace_and_sandbox_observation_rules() {
    use SandboxObservation::*;
    use WorkspaceObservation::*;

    assert_eq!(
        workspace_observation(false, Some(b"sandbox_create_timeout")),
        ObserveParent
    );
    assert_eq!(
        workspace_observation(true, Some(b"sandbox_create_timeout")),
        ColdSandboxTimeout
    );
    assert_eq!(
        workspace_observation(true, Some(b"sandbox_create_timeout_extra")),
        WorkspaceFailure
    );
    assert_eq!(
        workspace_observation(true, Some(b"repository_missing")),
        RepositoryFailure
    );
    assert_eq!(
        workspace_observation(true, Some(b"repository")),
        WorkspaceFailure
    );
    assert_eq!(workspace_observation(true, None), WorkspaceFailure);

    assert_eq!(
        sandbox_observation(Some("original"), "original", false),
        Accepted
    );
    assert_eq!(
        sandbox_observation(Some("foreign"), "original", true),
        WorkspaceBelongsToAnotherSandbox
    );
    assert_eq!(sandbox_observation(None, "original", true), SandboxFailed);

    assert_eq!(first_ready_workspace(&[]), None);
    assert_eq!(first_ready_workspace(&[false, false]), None);
    assert_eq!(first_ready_workspace(&[false, true, true]), Some(1));
    assert_eq!(first_ready_workspace(&[true, true]), Some(0));
}

#[test]
fn parent_wait_claim_caps_only_the_longer_budgets() {
    use cma_sandbox_ops::lifecycle_parent_progress::lifecycle_claim_wait;
    assert_eq!(lifecycle_claim_wait(0), 0);
    assert_eq!(lifecycle_claim_wait(179_999_999_999), 179_999_999_999);
    assert_eq!(lifecycle_claim_wait(180_000_000_000), 180_000_000_000);
    assert_eq!(lifecycle_claim_wait(180_000_000_001), 180_000_000_000);
    assert_eq!(lifecycle_claim_wait(u128::MAX), 180_000_000_000);
}

#[test]
fn parent_progress_qualifies_each_original_observation() {
    use cma_sandbox_domain::status::SandboxStatus::{Active, Provisioning};
    use cma_sandbox_ops::lifecycle_parent_progress::{lifecycle_parent_progress, ParentProgress};

    let neither = ParentProgress { sandbox: false, credential: false };
    let runtime_only = ParentProgress { sandbox: true, credential: false };
    let credential_only = ParentProgress { sandbox: false, credential: true };
    let both = ParentProgress { sandbox: true, credential: true };
    assert_eq!(lifecycle_parent_progress(neither, Provisioning, false, false), neither);
    assert_eq!(lifecycle_parent_progress(neither, Provisioning, true, false), runtime_only);
    assert_eq!(lifecycle_parent_progress(neither, Provisioning, false, true), credential_only);
    assert_eq!(lifecycle_parent_progress(neither, Active, false, false), both);
    assert_eq!(lifecycle_parent_progress(credential_only, Active, false, false), runtime_only);
    assert_eq!(lifecycle_parent_progress(runtime_only, Active, false, false), credential_only);
    assert_eq!(lifecycle_parent_progress(both, Active, true, true), neither);
}

#[test]
fn parent_wait_routes_the_actual_claim_and_final_reads() {
    use cma_sandbox_ops::lifecycle_parent_progress::{
        parent_claim_route, parent_final_route, ParentClaimObservation, ParentClaimRoute,
        ParentFinalObservation, ParentFinalRoute,
    };

    assert!(matches!(parent_claim_route(
        ParentClaimObservation::<&str, _>::TemporarilyUnavailable("original"),
        false,
    ), ParentClaimRoute::Propagate("original")));
    assert!(matches!(parent_claim_route(
        ParentClaimObservation::<&str, _>::TemporarilyUnavailable("original"),
        true,
    ), ParentClaimRoute::RetryAfterClaim));
    assert!(matches!(parent_claim_route(
        ParentClaimObservation::<&str, &str>::TimedOut,
        false,
    ), ParentClaimRoute::Unavailable));
    assert!(matches!(parent_claim_route(
        ParentClaimObservation::<&str, &str>::TimedOut,
        true,
    ), ParentClaimRoute::RetryAfterClaim));
    assert!(matches!(parent_claim_route(
        ParentClaimObservation::<&str, _>::Refused("original refusal"),
        true,
    ), ParentClaimRoute::Propagate("original refusal")));
    assert!(matches!(parent_final_route(ParentFinalObservation::<_, &str>::Ready("workspace")),
        ParentFinalRoute::Ready("workspace")));
    assert!(matches!(parent_final_route(ParentFinalObservation::<&str, _>::Refused("original refusal")),
        ParentFinalRoute::Propagate("original refusal")));
    for observation in [
        ParentFinalObservation::<&str, &str>::TemporarilyUnavailable,
        ParentFinalObservation::Pending,
        ParentFinalObservation::TimedOut,
    ] {
        assert!(matches!(parent_final_route(observation), ParentFinalRoute::ReadinessTimeout));
    }
}
