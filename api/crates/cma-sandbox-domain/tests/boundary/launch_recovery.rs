use cma_sandbox_domain::{
    credential::{SandboxCredentialAuthority, SandboxCredentialSource, SandboxSignInState},
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    profiles::ModelAccess,
    provision::SandboxWorkLease,
    runtime_binding::RuntimeBinding,
    sandbox::launch_recovery::{
        failed_service_grant_is_bound, initial_credential_matches, launch_bound_time_matches,
        launch_credential_time_matches, launch_origin_matches, launch_replay_route,
        launch_runtime_identity_matches, next_launch_repair_revision, provision_replay_credential,
        repair_work_is_quiescent, settled_replay_credential, sign_in_matches_model,
        unique_reached_service, valid_launch_id, valid_safe_text, valid_work_schedule,
        LaunchCredentialSnapshot, LaunchRepairReplay, ReplayCredentialAuthority,
    },
    sandbox::TypedFailure,
    sandbox_origin::SandboxOrigin,
    status::SandboxStatus,
};

#[test]
fn launch_recovery_uses_the_exact_origin() {
    let origin = SandboxOrigin::Trigger {
        launch_id: " fixture ".into(),
    };
    assert!(valid_launch_id(" fixture "));
    assert!(launch_origin_matches(&origin, " fixture "));
    assert!(!launch_origin_matches(&origin, "fixture"));
    assert!(!launch_origin_matches(&SandboxOrigin::Manual, " fixture "));
    let lifecycle = SandboxOrigin::Lifecycle {
        operation_id: " fixture ".into(),
    };
    assert!(!launch_origin_matches(&lifecycle, " fixture "));
}

#[test]
fn launch_recovery_text_checks_bytes_and_control_scalars() {
    assert!(valid_safe_text("é", 2));
    assert!(!valid_safe_text("é", 1));
    assert!(!valid_safe_text(" é", 3));
    assert!(!valid_safe_text("e\u{0085}f", 8));
    assert!(!valid_safe_text("", 8));
}

#[test]
fn launch_recovery_work_requires_an_earlier_lease_fence() {
    let at = "2026-11-16T00:00:00Z";
    let lease = Some(SandboxWorkLease {
        holder: "worker".into(),
        fence: 8,
        expires_at: at.into(),
    });
    assert!(!valid_work_schedule(at, 8, &lease));
    assert!(valid_work_schedule(at, 9, &lease));
    assert!(!valid_work_schedule("bad", 9, &lease));
    assert!(!valid_work_schedule(at, 0, &None));
}

#[test]
fn launch_recovery_keeps_model_sign_in_modes() {
    assert!(sign_in_matches_model(
        ModelAccess::OwnCredentials,
        SandboxSignInState::Complete
    ));
    assert!(!sign_in_matches_model(
        ModelAccess::OwnCredentials,
        SandboxSignInState::NotRequired
    ));
    assert!(sign_in_matches_model(
        ModelAccess::ChronoaiManaged,
        SandboxSignInState::NotRequired
    ));
    assert!(!sign_in_matches_model(
        ModelAccess::ChronoaiManaged,
        SandboxSignInState::Required
    ));
}

#[test]
fn launch_recovery_refuses_delivery_before_the_first_generation() {
    let services = [cma_types::ServiceId::new("service")];
    let mut credential = LaunchCredentialSnapshot {
        reaches: &services,
        generation: 0,
        delivered: false,
        current: &None,
        pending: &None,
        revocations: &[],
        sign_in: SandboxSignInState::NotRequired,
    };
    assert!(initial_credential_matches(
        credential,
        ModelAccess::ChronoaiManaged
    ));
    credential.delivered = true;
    assert!(!initial_credential_matches(
        credential,
        ModelAccess::ChronoaiManaged
    ));
}

#[test]
fn launch_recovery_binds_one_exact_service() {
    let service = cma_types::ServiceId::new("fixture");
    let both = [service.clone(), service.clone()];
    let scope = [service];
    let mut failure = Some(TypedFailure {
        class: "service_not_granted".into(),
        detail: "fixture".into(),
    });
    assert!(failed_service_grant_is_bound(&failure, &scope));
    assert!(!failed_service_grant_is_bound(&failure, &both));
    assert!(!unique_reached_service("fixture", &both));
    assert!(!unique_reached_service("other", &scope));
    failure.as_mut().unwrap().class = "different".into();
    assert!(!failed_service_grant_is_bound(&failure, &scope));
}

#[test]
fn launch_recovery_replay_keeps_the_provision_phase() {
    let mut lease = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::ProvisionSandbox,
        "member".into(),
        10,
    )
    .unwrap();
    assert_eq!(
        launch_replay_route(SandboxStatus::Provisioning, Some(&lease.observe()), 2),
        LaunchRepairReplay::Provisioning
    );
    assert_eq!(
        launch_replay_route(SandboxStatus::Active, Some(&lease.observe()), 0),
        LaunchRepairReplay::Settled
    );
    assert_eq!(
        launch_replay_route(SandboxStatus::Active, Some(&lease.observe()), 1),
        LaunchRepairReplay::Ineligible
    );
    lease.phase = OpExecPhase::FencingRollback;
    assert_eq!(
        launch_replay_route(SandboxStatus::Provisioning, Some(&lease.observe()), 0),
        LaunchRepairReplay::Ineligible
    );
}

#[test]
fn launch_replay_borrows_only_the_eligible_credential() {
    let services = [cma_types::ServiceId::new("service")];
    let authority = Some(SandboxCredentialAuthority {
        generation: 1,
        provider_key_id: "fixture-key".into(),
        provider_state_version: 1,
        issued_at: "2026-11-16T00:00:00Z".into(),
        expires_at: "2026-11-16T00:01:00Z".into(),
        grant_fingerprint: "fixture-grant".into(),
    });
    let pending = LaunchCredentialSnapshot {
        reaches: &services,
        generation: 1,
        delivered: false,
        current: &None,
        pending: &authority,
        revocations: &[],
        sign_in: SandboxSignInState::NotRequired,
    };
    assert_eq!(
        provision_replay_credential(pending),
        Some(ReplayCredentialAuthority {
            authority: authority.as_ref().unwrap(),
            generation: 1
        })
    );
    assert_eq!(settled_replay_credential(pending), None);
    let current = LaunchCredentialSnapshot {
        generation: 2,
        delivered: true,
        current: &authority,
        pending: &None,
        ..pending
    };
    assert_eq!(
        settled_replay_credential(current),
        Some(ReplayCredentialAuthority {
            authority: authority.as_ref().unwrap(),
            generation: 2
        })
    );
    assert_eq!(provision_replay_credential(current), None);
    let inconsistent = LaunchCredentialSnapshot {
        pending: &authority,
        ..current
    };
    assert_eq!(settled_replay_credential(inconsistent), None);
}

#[test]
fn launch_recovery_allows_binding_at_the_update_time() {
    let at = "2026-11-16T00:00:02Z";
    let earlier = "2026-11-16T00:00:01Z";
    assert!(launch_bound_time_matches(at, at));
    assert!(launch_bound_time_matches(earlier, at));
    assert!(!launch_bound_time_matches(at, earlier));
    assert!(!launch_bound_time_matches(at, "bad"));
}

#[test]
fn launch_repair_revision_refuses_exhaustion() {
    assert_eq!(next_launch_repair_revision(12), Some(13));
    assert_eq!(next_launch_repair_revision(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(next_launch_repair_revision(u64::MAX), None);
}

#[test]
fn launch_recovery_managed_expiry_must_follow_issue() {
    let at = "2026-11-16T00:00:00Z";
    let mut authority = SandboxCredentialAuthority {
        generation: 1,
        provider_key_id: "key".into(),
        provider_state_version: 1,
        issued_at: at.into(),
        expires_at: at.into(),
        grant_fingerprint: "fixture".into(),
    };
    let managed = SandboxCredentialSource::Managed;
    assert!(!launch_credential_time_matches(&managed, &authority, at));
    authority.expires_at = "2026-11-16T00:00:01Z".into();
    assert!(launch_credential_time_matches(&managed, &authority, at));
    authority.expires_at.clear();
    let supplied = SandboxCredentialSource::Provided {
        key_sha256: "a".repeat(64),
    };
    assert!(launch_credential_time_matches(&supplied, &authority, at));
    assert!(!launch_credential_time_matches(
        &supplied,
        &authority,
        "2026-11-15T23:59:59Z"
    ));
}

#[test]
fn launch_repair_requires_quiescent_work() {
    let at = "2026-11-16T00:00:01Z";
    let lease = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::RetireSandbox,
        "member".into(),
        10,
    )
    .unwrap();
    assert!(repair_work_is_quiescent(None, &None, 0, at));
    assert!(!repair_work_is_quiescent(None, &None, 1, at));
    assert!(!repair_work_is_quiescent(
        Some(&lease.observe()),
        &None,
        0,
        at
    ));
    assert!(!repair_work_is_quiescent(None, &None, 0, "bad"));
    let worker = Some(SandboxWorkLease {
        holder: "worker".into(),
        fence: 1,
        expires_at: at.into(),
    });
    assert!(!repair_work_is_quiescent(None, &worker, 0, at));
}

#[test]
fn launch_recovery_requires_the_exact_boot_and_generation() {
    let mut runtime = RuntimeBinding {
        runtime_id: "runtime".into(),
        runtime_version: "version".into(),
        provision_generation: Some(4),
        boot_id: Some("0".repeat(32)),
        bound_at: "2026-11-16T00:00:00Z".into(),
    };
    assert!(launch_runtime_identity_matches(&runtime, 4));
    assert!(!launch_runtime_identity_matches(&runtime, 5));
    runtime.boot_id = Some("A".repeat(32));
    assert!(!launch_runtime_identity_matches(&runtime, 4));
    runtime.boot_id = None;
    assert!(!launch_runtime_identity_matches(&runtime, 4));
    runtime.boot_id = Some("0".repeat(32));
    runtime.provision_generation = Some(0);
    assert!(!launch_runtime_identity_matches(&runtime, 0));
}
