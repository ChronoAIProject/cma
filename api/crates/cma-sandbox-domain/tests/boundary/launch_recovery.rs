use cma_sandbox_domain::{
    credential::{SandboxCredentialAuthority, SandboxCredentialSource, SandboxSignInState},
    execution::ProvisioningExecution,
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    profiles::ModelAccess,
    provision::SandboxWorkLease,
    runtime_binding::RuntimeBinding,
    sandbox::launch_recovery::{
        install_launch_change, LaunchRuntimeStart, launch_runtime_candidate, launch_scoped_home, launch_checked_runtime, validated_launch_candidate,
        launch_failure_is_eligible, launch_replay_is_admitted, launch_repair_work_matches,
        LaunchWorkObservation, launch_runtime_details_match, initial_lifecycle_matches, InitialLifecycle,
        plan_launch_repair, launch_authority_matches, launch_replay_credentials_match,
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
    assert!(launch_failure_is_eligible(SandboxStatus::Failed, &failure, &scope));
    assert!(!launch_failure_is_eligible(SandboxStatus::Active, &failure, &scope));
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
    let services = [cma_types::ServiceId::new("service")];
    let work = LaunchWorkObservation {
        ready_at: at, next_fence: 0, worker: &None, attempts: 0, operation: None,
    };
    let initial = LaunchCredentialSnapshot {
        reaches: &services, generation: 0, delivered: false, current: &None,
        pending: &None, revocations: &[], sign_in: SandboxSignInState::NotRequired,
    };
    let runtime = RuntimeBinding {
        runtime_id: "runtime".into(), runtime_version: "version".into(), bound_at: at.into(),
        boot_id: Some("0".repeat(32)), provision_generation: Some(1),
    };
    assert!(launch_repair_work_matches(
        launch_checked_runtime::<u64>(Ok(Ok("identity".into())), &runtime, Some(ProvisioningExecution::default()), at), work, initial, ModelAccess::ChronoaiManaged,
    ).is_some());
    assert!(launch_repair_work_matches(None, work, initial, ModelAccess::ChronoaiManaged).is_none());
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

#[test]
fn launch_credential_endpoint_has_a_byte_limit() {
    use cma_sandbox_domain::binding::endpoint::valid_tool_endpoint;

    assert!(valid_tool_endpoint(&"é".repeat(2048)));
    assert!(!valid_tool_endpoint(&"é".repeat(2049)));
    for invalid in ["", "a b", "a\u{2003}b", "a\u{0080}b", "a\u{007f}b"] {
        assert!(!valid_tool_endpoint(invalid));
    }
}

#[test]
fn launch_credential_source_is_exact() {
    let managed = SandboxCredentialSource::Managed;
    assert!(managed.is_managed());
    assert!(managed.validate());
    for (digest, expected) in [
        ("a".repeat(64), true),
        ("A".repeat(64), false),
        ("a".repeat(63), false),
        ("g".repeat(64), false),
    ] {
        let source = SandboxCredentialSource::Provided { key_sha256: digest };
        assert!(!source.is_managed());
        assert_eq!(source.validate(), expected);
    }
    for (id, endpoint, expected) in [
        ("bind", None, true),
        ("bind", Some("host"), true),
        ("", None, false),
        ("bind", Some("bad host"), false),
    ] {
        let source = SandboxCredentialSource::Binding {
            binding_id: id.into(),
            tool_endpoint: endpoint.map(str::to_owned),
        };
        assert_eq!(source.validate(), expected);
    }
}

#[test]
fn launch_credential_receipt_matches_source() {
    let supplied = SandboxCredentialSource::Provided { key_sha256: "a".repeat(64) };
    let binding = SandboxCredentialSource::Binding {
        binding_id: "bind".into(),
        tool_endpoint: None,
    };
    let mut authority = SandboxCredentialAuthority {
        generation: 1,
        provider_key_id: format!("provided-{}", "a".repeat(64)),
        provider_state_version: 1,
        issued_at: "2026-11-16T00:00:00Z".into(),
        expires_at: String::new(),
        grant_fingerprint: "fixture".into(),
    };
    assert!(supplied.accepts(&authority));
    assert!(binding.accepts(&authority));
    authority.provider_state_version = 2;
    assert!(!supplied.accepts(&authority));
    assert!(!binding.accepts(&authority));
    authority.provider_state_version = 1;
    authority.provider_key_id = format!("provided-{}", "b".repeat(64));
    assert!(!supplied.accepts(&authority));
    assert!(binding.accepts(&authority));
    authority.provider_key_id.replace_range(0..1, "P");
    assert!(!binding.accepts(&authority));
    authority.provider_key_id = format!("provided-{}", "A".repeat(64));
    assert!(!binding.accepts(&authority));
    authority.provider_key_id = format!("provided-{}", "a".repeat(64));
    authority.expires_at = "2026-11-16T00:00:01Z".into();
    assert!(!binding.accepts(&authority));
    assert!(!supplied.accepts(&authority));
    assert!(SandboxCredentialSource::Managed.accepts(&authority));
}

#[test]
fn launch_replay_checks_selected_authority() {
    let at = "2026-11-16T00:00:00Z";
    let source = SandboxCredentialSource::Managed;
    let services = [cma_types::ServiceId::new("service")];
    let authority = Some(SandboxCredentialAuthority {
        generation: 1,
        provider_key_id: "fixture-key".into(),
        provider_state_version: 1,
        issued_at: at.into(),
        expires_at: "2026-11-16T00:01:00Z".into(),
        grant_fingerprint: "fixture".into(),
    });
    let lease = ActiveOpLease::successor(
        None, "operation".into(), MajorOpKind::ProvisionSandbox, "member".into(), 10,
    ).unwrap();
    let observed = lease.observe();
    let pending = LaunchCredentialSnapshot {
        reaches: &services, generation: 1, delivered: false,
        pending: &authority, current: &None, revocations: &[],
        sign_in: SandboxSignInState::NotRequired,
    };
    let selected = provision_replay_credential(pending).unwrap();
    assert!(launch_authority_matches(&source, selected, at));
    assert!(!launch_authority_matches(&source, ReplayCredentialAuthority {
        generation: 2, ..selected
    }, at));
    let check = |status, custody, access| {
        launch_replay_credentials_match(status, Some(&observed), 0, custody, &source, access, at)
    };
    let managed = ModelAccess::ChronoaiManaged;
    let initial = LaunchCredentialSnapshot { generation: 0, pending: &None, ..pending };
    assert!(check(SandboxStatus::Provisioning, initial, managed));
    let work = LaunchWorkObservation {
        ready_at: at, next_fence: 0, worker: &None, attempts: 0, operation: Some(&observed),
    };
    let runtime = RuntimeBinding {
        runtime_id: "runtime".into(), runtime_version: "version".into(), bound_at: at.into(),
        boot_id: Some("0".repeat(32)), provision_generation: Some(1),
    };
    let ready = || launch_checked_runtime::<u64>(Ok(Ok("identity".into())), &runtime, Some(ProvisioningExecution::default()), at);
    assert!(!launch_replay_is_admitted(ready(), work, SandboxStatus::Provisioning, initial, &source, managed));
    assert!(launch_replay_is_admitted(
        ready(), LaunchWorkObservation { next_fence: 1, ..work },
        SandboxStatus::Provisioning, initial, &source, managed,
    ));
    assert!(!check(SandboxStatus::Active, initial, managed));
    assert!(check(SandboxStatus::Provisioning, pending, managed));
    assert!(!check(SandboxStatus::Active, pending, managed));
    let current = LaunchCredentialSnapshot {
        delivered: true, current: &authority, pending: &None, ..pending
    };
    assert!(check(SandboxStatus::Active, current, managed));
    assert!(!check(SandboxStatus::Active, current, ModelAccess::OwnCredentials));
    assert!(!check(SandboxStatus::Active, LaunchCredentialSnapshot {
        generation: 2, ..current
    }, managed));
}

#[test]
fn launch_repair_plan_preserves_refusal_order() {
    use cma_sandbox_domain::SandboxModelError;

    let at = "2026-11-16T00:00:00Z";
    let lease = ActiveOpLease::successor(
        None, "launch".into(), MajorOpKind::ProvisionSandbox, "member".into(), 100,
    ).unwrap();
    let runtime = RuntimeBinding {
        runtime_id: "runtime".into(), runtime_version: "version".into(), bound_at: at.into(),
        boot_id: Some("0".repeat(32)), provision_generation: Some(1),
    };
    let origin = SandboxOrigin::Trigger { launch_id: "launch".into() };
    let work = LaunchWorkObservation { ready_at: at, next_fence: 1, worker: &None, attempts: 0, operation: None };
    let services = [cma_types::ServiceId::new("service")];
    let custody = LaunchCredentialSnapshot {
        reaches: &services, generation: 0, delivered: false, current: &None,
        pending: &None, revocations: &[], sign_in: SandboxSignInState::NotRequired,
    };
    let runtime = launch_checked_runtime::<u64>(
        Ok(Ok("identity".into())), &runtime, Some(ProvisioningExecution::default()), at,
    );
    let permit = launch_repair_work_matches(runtime, work, custody, ModelAccess::ChronoaiManaged);
    let plan = |requested: &str, previous: Option<&ActiveOpLease>, lease: ActiveOpLease, revision| {
        plan_launch_repair(&origin, "launch", permit, requested.into(), previous, lease, revision)
    };
    let change = plan(at, None, lease.clone(), 7).unwrap();
    assert_eq!(change.revision, 8);
    assert_eq!(change.status, SandboxStatus::Provisioning);
    assert_eq!(change.updated_at, at);
    assert_eq!(change.ready_at, at);
    assert_eq!(change.attempts, 0);
    assert!(change.failure.is_none() && change.worker.is_none());
    assert_eq!(change.operation, lease);
    let mut revision = 7;
    let mut status = SandboxStatus::Failed;
    let mut failure = Some(TypedFailure { class: "failed".into(), detail: "service".into() });
    let mut updated_at = String::new();
    let mut ready_at = String::new();
    let mut attempts = 8;
    let mut worker = Some(SandboxWorkLease { holder: "worker".into(), fence: 4, expires_at: at.into() });
    let mut operation = None;
    install_launch_change(
        change, &mut revision, &mut status, &mut failure, &mut updated_at,
        &mut ready_at, &mut attempts, &mut worker, &mut operation,
    );
    assert_eq!(revision, 8);
    assert_eq!(status, SandboxStatus::Provisioning);
    assert_eq!(attempts, 0);
    assert_eq!(operation, Some(lease.clone()));
    assert_eq!(updated_at, at);
    assert_eq!(ready_at, at);
    assert!(failure.is_none() && worker.is_none());
    let mut wrong = lease.clone();
    wrong.deadline_at_ms += 1;
    let invalid = SandboxModelError::invalid_value("sandbox.launch_recovery");
    let fenced = SandboxModelError::invalid_value("sandbox.operation_lease");
    assert_eq!(plan("bad", None, wrong.clone(), u64::MAX).err(), Some(invalid.clone()));
    assert_eq!(plan(at, None, wrong, u64::MAX).err(), Some(fenced.clone()));
    assert_eq!(plan(at, Some(&lease), lease.clone(), 7).err(), Some(fenced));
    assert_eq!(plan(at, None, lease, u64::MAX).err(), Some(invalid));
}

#[test]
fn launch_recovery_checks_the_entire_initial_frame() {
    let runtime = RuntimeBinding {
        runtime_id: "runtime".into(),
        runtime_version: "version".into(),
        provision_generation: Some(4),
        boot_id: Some("0".repeat(32)),
        bound_at: "2026-11-16T00:00:00Z".into(),
    };
    let mut state = InitialLifecycle {
        runtime: Some(&runtime),
        high_water: 4,
        next_authority: 1,
        checkpoint_epoch: 0,
        rotations: 0,
        owner_slot_released: false,
        settled_rollback_update: false,
        unpublished_recovery_attempted: false,
        committed_revive_failure: None,
        suspended_runtime: None,
        retirement_archive: None::<&()>,
        interruption: None::<&()>,
        home_recovery: None::<&()>,
        home_restore: None::<&()>,
        superseded_homes: &[] as &[()],
        runtime_provision: None::<&()>,
        failed_provision: None::<&()>,
        checkpoint_capture: None::<&()>,
        background_checkpoint: None::<&()>,
        latest: None::<&()>,
        previous: None::<&()>,
        runtime_update: None::<&()>,
        pending_followup_update: None::<&()>,
        runtime_image_origin: None::<&()>,
        retained_startup_policy: None::<&()>,
        custom_runtime: None::<&()>,
        runtime_migration_admission: None::<&()>,
        unpublished_recovery: None::<&()>,
        checkpoint_capture_completed_at: None,
        rotated_at: None,
        paused_notice: None,
        rollback_image: None,
        trigger_machine_image: None,
        retired_at: None,
        purge_after: None,
    };
    assert!(initial_lifecycle_matches(&state));
    let start = state.begin_replay().unwrap();
    assert_eq!(start.runtime, &runtime);
    assert_eq!(start.high_water, 4);
    let services = [cma_types::ServiceId::new("service")];
    let failure = Some(TypedFailure { class: "service_not_granted".into(), detail: "service".into() });
    assert!(state.begin_repair(SandboxStatus::Failed, &failure, &services).is_some());
    assert!(state.begin_repair(SandboxStatus::Active, &failure, &services).is_none());
    state.owner_slot_released = true;
    assert!(!initial_lifecycle_matches(&state));
    assert!(state.begin_replay().is_none());
    assert!(state.begin_repair(SandboxStatus::Failed, &failure, &services).is_none());
    state.owner_slot_released = false;
    state.committed_revive_failure = Some(&(5, "failure"));
    assert!(!initial_lifecycle_matches(&state));
    state.committed_revive_failure = None;
    state.latest = Some(&());
    assert!(!initial_lifecycle_matches(&state));
    state.latest = None;
    state.unpublished_recovery_attempted = true;
    assert!(!initial_lifecycle_matches(&state));
    state.unpublished_recovery_attempted = false;
    state.high_water = 5;
    assert!(!initial_lifecycle_matches(&state));
}

#[test]
fn launch_recovery_checks_runtime_execution() {
    let at = "2026-11-16T00:00:00Z";
    let mut runtime = RuntimeBinding {
        runtime_id: "runtime".into(),
        runtime_version: "version".into(),
        provision_generation: Some(4),
        boot_id: Some("0".repeat(32)),
        bound_at: at.into(),
    };
    let mut execution = ProvisioningExecution::default();
    assert!(launch_runtime_details_match(&runtime, Some(execution), at));
    assert!(!launch_runtime_details_match(&runtime, None, at));
    execution.clone_depth = 0;
    assert!(!launch_runtime_details_match(&runtime, Some(execution), at));
    execution.clone_depth = 1;
    runtime.runtime_version.push(' ');
    assert!(!launch_runtime_details_match(&runtime, Some(execution), at));
    runtime.runtime_version.pop();
    assert!(!launch_runtime_details_match(
        &runtime, Some(execution), "2026-11-15T23:59:59Z",
    ));
}

#[test]
fn launch_runtime_needs_the_original_home_and_attachment() {
    let at = "2026-11-16T00:00:00Z";
    let mut runtime = RuntimeBinding {
        runtime_id: "runtime".into(),
        runtime_version: "version".into(),
        provision_generation: Some(4),
        boot_id: None,
        bound_at: at.into(),
    };
    let home = 1u64;
    let attachment = 2u64;
    assert!(launch_runtime_candidate(Some(LaunchRuntimeStart { runtime: &runtime, high_water: 4 }), Some(&home), Some(&attachment)).is_none());
    runtime.boot_id = Some("0".repeat(32));
    assert_eq!(launch_runtime_candidate(Some(LaunchRuntimeStart { runtime: &runtime, high_water: 4 }), Some(&home), Some(&attachment)),
        Some((&runtime, &home, &attachment)));
    assert!(launch_runtime_candidate::<u64, u64>(Some(LaunchRuntimeStart { runtime: &runtime, high_water: 4 }), Some(&home), None).is_none());
    assert!(launch_scoped_home(Ok(()), Some(&home)));
    assert!(!launch_scoped_home::<u64>(Ok(()), None));
    assert!(!launch_scoped_home(Err(cma_sandbox_domain::SandboxModelError::invalid_value("sandbox.home")), Some(&home)));
    let execution = Some(ProvisioningExecution::default());
    assert!(launch_checked_runtime::<u64>(Ok(Ok("identity".into())), &runtime, execution, at).is_some());
    assert!(launch_checked_runtime(Ok(Err(1u64)), &runtime, execution, at).is_none());
    assert!(launch_checked_runtime(Err(1u64), &runtime, execution, at).is_none());
}

#[test]
fn launch_repair_publishes_only_a_valid_candidate() {
    let invalid = cma_sandbox_domain::SandboxModelError::invalid_value("sandbox.name");
    assert_eq!(validated_launch_candidate(7u64, Err(invalid.clone())), Err(invalid));
    assert_eq!(validated_launch_candidate(7u64, Ok(())), Ok(7));
}
