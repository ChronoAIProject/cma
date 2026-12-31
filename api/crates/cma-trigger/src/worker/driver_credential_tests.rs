use super::*;

#[test]
fn retained_resource_lookup_refuses_corruption_without_retrying() {
    let unavailable = resolution_error(LaunchResolutionError::Unavailable("private-detail".into()));
    let corrupt = resolution_error(LaunchResolutionError::Corrupt("private-detail".into()));
    assert_eq!(
        unavailable,
        LaunchResourceError::retryable(
            "launch_dependency_unavailable",
            "A launch dependency is temporarily unavailable",
        )
    );
    assert_eq!(
        corrupt,
        LaunchResourceError::terminal(
            "launch_resource_invalid",
            "Stored launch resource data is not usable",
        )
    );
}

#[test]
fn store_reads_keep_unavailable_and_other_refusals_distinct() {
    use layer2_core::profiles::ProfileStoreError;
    use layer2_core::sandbox::store::SandboxStoreError;

    for error in [
        trigger_error(TriggerStoreError::Unavailable("store outage".into())),
        profile_error(ProfileStoreError::Unavailable("store outage".into())),
        resource_error(SandboxStoreError::Unavailable("store outage".into())),
    ] {
        assert_eq!(error.code, "launch_dependency_unavailable");
        assert!(error.retryable);
        assert!(!error.safe_detail.contains("store outage"));
    }
    for error in [
        trigger_error(TriggerStoreError::NotFound),
        profile_error(ProfileStoreError::ReferenceUnavailable),
        resource_error(SandboxStoreError::AuthorityEnded),
    ] {
        assert_eq!(error.code, "launch_resource_invalid");
        assert!(!error.retryable);
    }
}

#[test]
fn checkpoint_wait_is_distinct_from_provider_and_workspace_failures() {
    assert_eq!(
        agent_service_error(AgentServiceError::SandboxNotReady).code,
        "launch_sandbox_not_ready"
    );
    assert_eq!(
        workspace_service_error(WorkspaceServiceError::SandboxNotReady).code,
        "launch_sandbox_not_ready"
    );
    for failure in [
        agent_service_error(AgentServiceError::WorkspaceNotReady),
        agent_service_error(AgentServiceError::Unavailable("unavailable".into())),
        workspace_service_error(WorkspaceServiceError::Unavailable("unavailable".into())),
    ] {
        assert_eq!(failure.code, "launch_dependency_unavailable");
        assert!(failure.retryable);
    }
}

#[test]
fn credential_prerequisite_lost_after_launch_acceptance_keeps_the_actionable_code() {
    let failure = sandbox_service_error(SandboxServiceError::CredentialSetupRequired);
    assert_eq!(failure.code, "sandbox_credential_setup_required");
    assert!(!failure.retryable);
    assert!(failure.safe_detail.contains("same account"));
    let outage =
        sandbox_service_error(SandboxServiceError::Unavailable("private-authority".into()));
    assert!(outage.retryable);
    assert_eq!(outage.code, "launch_dependency_unavailable");
    assert!(!outage.safe_detail.contains("private-authority"));
}

#[test]
fn global_capacity_keeps_the_original_launch_retryable() {
    let failure = sandbox_service_error(SandboxServiceError::GlobalCapacityReached);
    assert_eq!(failure.code, "sandbox_capacity_unavailable");
    assert!(failure.retryable);
    let owner_limit = sandbox_service_error(SandboxServiceError::SandboxLimitReached {
        limit: 1,
        live: 1,
        usage: Default::default(),
    });
    assert_eq!(owner_limit.code, "sandbox_limit_reached");
    assert!(!owner_limit.retryable);
}
