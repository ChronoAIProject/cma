use super::*;
use crate::sandbox::runtime_update_lifecycle_tests::successor;
use crate::sandbox::{lifecycle::MajorOpKind, next_replacement_runtime_generation};

fn failed_revival() -> SandboxUnpublishedRecoverySnapshot {
    fail(stalled_revival())
}

fn fail(mut held: SandboxUnpublishedRecoverySnapshot) -> SandboxUnpublishedRecoverySnapshot {
    let sandbox = &mut held.sandbox;
    let evidence = sandbox.failed_provision_evidence().unwrap();
    sandbox.lifecycle.cancel_operation();
    sandbox.lifecycle.failed_provision = Some(evidence);
    sandbox.work.settle(NOW.into());
    sandbox
        .transition(
            SandboxStatus::Failed,
            NOW.into(),
            Some(failure("provisioning_failed")),
        )
        .unwrap();
    sandbox.validate().unwrap();
    held
}

#[test]
fn terminal_failed_allocation_retains_exact_source_and_can_recover_above_reserved_generation() {
    let original = stalled_revival();
    let held = fail(original.clone());
    held.validate().unwrap();
    assert_eq!(held.sandbox.status, SandboxStatus::Failed);
    assert_eq!(
        held.sandbox.operation_lease(),
        original.sandbox.operation_lease()
    );
    assert!(held.sandbox.lifecycle.runtime_provision.is_none());
    assert!(held.sandbox.in_flight_operation().is_none());
    let evidence = held.sandbox.lifecycle.failed_provision.as_ref().unwrap();
    assert_eq!(
        Some(&evidence.reservation),
        original.sandbox.lifecycle.runtime_provision.as_ref()
    );
    assert_eq!(
        Some(&evidence.operation),
        original.sandbox.operation_lease()
    );
    assert_eq!(
        Some(&evidence.source),
        original.sandbox.lifecycle.suspended_runtime.as_deref()
    );
    assert_eq!(held.sandbox.lifecycle.home, original.sandbox.lifecycle.home);
    let encoded = serde_json::to_vec(&held.sandbox).unwrap();
    let mut decoded: Sandbox = serde_json::from_slice(&encoded).unwrap();
    decoded.hydrate_operation_lease(held.sandbox.operation_lease().cloned());
    assert_eq!(decoded, held.sandbox);
    decoded.validate().unwrap();

    let mut requested = request(held.clone());
    requested.proof.boot_id = None;
    requested.proof.runtime_process_absent = true;
    requested.proof.reserved_provision = Some(evidence.reservation.clone());
    let mut after = apply_unpublished_runtime_recovery(
        &held,
        &requested,
        successor(&held.sandbox, MajorOpKind::UpdateSandboxImage),
    )
    .unwrap()
    .sandbox;
    assert!(after.lifecycle.failed_provision.is_none());
    assert_eq!(after.lifecycle.home, held.sandbox.lifecycle.home);
    assert_eq!(
        after.lifecycle.suspended_runtime,
        held.sandbox.lifecycle.suspended_runtime
    );
    held.sandbox
        .validate_runtime_generation_successor(&after)
        .unwrap();
    assert_eq!(after.retained_home_recovery().unwrap().source_generation, 1);
    assert!(after.require_unpublished_runtime_quiescence().is_err());
    let receipt = quiescence(&after);
    let lease = after.in_flight_operation().unwrap().clone();
    after
        .complete_unpublished_runtime_quiescence(
            receipt,
            &lease.owner_member,
            lease.op_fence,
            NOW.into(),
        )
        .unwrap();
    after
        .retained_home_recovery()
        .unwrap()
        .validate_for(&after)
        .unwrap();
    after.require_unpublished_runtime_quiescence().unwrap();
    assert_eq!(after.in_flight_operation(), Some(&lease));
    let generation =
        next_replacement_runtime_generation(after.lifecycle.runtime_generation_high_water, &[])
            .unwrap();
    assert_eq!(generation, 3);
    assert!(generation > evidence.reservation.generation);
    let mut replacement = after.retained_runtime_binding().unwrap().clone();
    replacement.runtime_version = after.admitted_runtime_update_target().unwrap().into();
    replacement.boot_id = Some(format!("{generation:032x}"));
    replacement.bound_at = NOW.into();
    assert!(after.validate_resumed_binding(&replacement).is_err());
    replacement.provision_generation = Some(generation);
    after.validate_resumed_binding(&replacement).unwrap();
}

#[test]
fn failed_allocation_never_recovers_from_high_water_without_exact_retained_evidence() {
    let mut legacy = failed_revival();
    legacy.sandbox.lifecycle.failed_provision = None;
    legacy.sandbox.validate().unwrap();
    assert_eq!(legacy.sandbox.lifecycle.runtime_generation_high_water, 2);
    assert!(!legacy.sandbox.unpublished_recovery_candidate());

    // A historical row can lack numbered custody and still permit fresh inspection.
    legacy.sandbox.hydrate_operation_lease(None);
    legacy.sandbox.lifecycle.next_authority = 2;
    assert!(legacy.sandbox.unpublished_recovery_candidate());
    legacy.validate().unwrap();
    // Selection permits a trusted fresh inspection, never admission from the
    // ceiling alone or a recreated historical reservation.
    assert!(apply_unpublished_runtime_recovery(
        &legacy,
        &request(legacy.clone()),
        successor(&legacy.sandbox, MajorOpKind::UpdateSandboxImage)
    )
    .is_err());
}

#[test]
fn failed_allocation_refuses_changed_source_home_authority_or_children() {
    for case in [
        "source",
        "home",
        "operation",
        "generation",
        "high_water",
        "owner",
        "agent",
        "lease",
        "proof",
    ] {
        let mut held = failed_revival();
        match case {
            "source" => held
                .sandbox
                .lifecycle
                .suspended_runtime
                .as_mut()
                .unwrap()
                .runtime_id
                .push('x'),
            "home" => held
                .sandbox
                .lifecycle
                .failed_provision
                .as_mut()
                .unwrap()
                .home
                .home_identity
                .push('x'),
            "operation" => held
                .sandbox
                .lifecycle
                .failed_provision
                .as_mut()
                .unwrap()
                .reservation
                .operation_id
                .push('x'),
            "generation" => {
                held.sandbox
                    .lifecycle
                    .failed_provision
                    .as_mut()
                    .unwrap()
                    .reservation
                    .generation += 1
            }
            "high_water" => held.sandbox.lifecycle.runtime_generation_high_water += 1,
            "owner" => held.sandbox.owner = crate::SubjectId("different-owner".into()),
            "agent" => held
                .agents
                .push(agent("agt_unexpected", "native-original", 0)),
            "lease" => {
                held.sandbox.work.lease = Some(crate::sandbox::SandboxWorkLease {
                    holder: HOLDER.into(),
                    fence: 2,
                    expires_at: END.into(),
                });
            }
            "proof" => {
                let mut requested = request(held.clone());
                requested.proof.runtime_process_absent = false;
                assert!(apply_unpublished_runtime_recovery(
                    &held,
                    &requested,
                    successor(&held.sandbox, MajorOpKind::UpdateSandboxImage)
                )
                .is_err());
                continue;
            }
            _ => unreachable!(),
        }
        assert!(held.validate().is_err(), "{case}");
    }
}

#[test]
fn generic_saves_cannot_erase_or_inject_failed_allocation_evidence() {
    let held = failed_revival().sandbox;
    let mut cleared = held.clone();
    cleared.lifecycle.failed_provision = None;
    assert!(held.validate_unpublished_recovery_save(&cleared).is_err());
    assert!(held
        .validate_runtime_generation_successor(&cleared)
        .is_err());
    assert!(cleared.validate_unpublished_recovery_save(&held).is_err());
    assert!(cleared
        .validate_runtime_generation_successor(&held)
        .is_err());
    let mut retired = held.clone();
    let retirement = successor(&retired, MajorOpKind::RetireSandbox);
    retired.begin_retirement(NOW.into(), retirement).unwrap();
    assert!(retired.lifecycle.failed_provision.is_none());
    held.validate_unpublished_recovery_save(&retired).unwrap();
    held.validate_runtime_generation_successor(&retired)
        .unwrap();
}

#[test]
fn unfinished_empty_workspace_requires_process_absence_and_keeps_prepare_pending() {
    use crate::profiles::{WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot};
    use crate::sandbox::{WorkspaceOrigin, WorkspaceSource, WorkspaceStatus, WorkspaceWorkState};
    let mut held = snapshot(false);
    held.agents.clear();
    held.sandbox.failure = Some(failure("provisioning_failed"));
    let workspace = Workspace {
        id: crate::WorkspaceId("wks_recovery".into()),
        sandbox_id: held.sandbox.id.clone(),
        owner: held.sandbox.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: crate::WorkspaceProfileId("wkp_recovery".into()),
            revision: 1,
            digest: "a".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "project".into(),
                },
                name: "project".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "project".into(),
        path: "/home/cma/project".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Preparing,
        work: WorkspaceWorkState::new(NOW.into()),
        next_worktree_number: 1,
        created_at: NOW.into(),
        ready_at: None,
        failed: None,
        removed_at: None,
        revision: 1,
    };
    held.workspaces.push(workspace.clone());
    let mut request = request(held.clone());
    assert!(apply_unpublished_runtime_recovery(
        &held,
        &request,
        successor(&held.sandbox, MajorOpKind::UpdateSandboxImage)
    )
    .is_err());
    request.proof.boot_id = None;
    request.proof.runtime_process_absent = true;
    let after = apply_unpublished_runtime_recovery(
        &held,
        &request,
        successor(&held.sandbox, MajorOpKind::UpdateSandboxImage),
    )
    .unwrap();
    assert_eq!(request.snapshot.workspaces, vec![workspace]);
    assert!(after
        .sandbox
        .require_unpublished_runtime_quiescence()
        .is_err());
    let mut setup = held.clone();
    setup.workspaces[0].resolved_commit = Some("a".repeat(40));
    assert!(setup.validate().is_err());
    let mut removing = held.clone();
    removing.workspaces[0].status = WorkspaceStatus::Removing;
    assert!(removing.validate().is_err());
    held.workspaces[0]
        .claim_work(HOLDER.into(), NOW, END.into())
        .unwrap();
    assert!(held.validate().is_err());
}

#[test]
fn existing_owner_revive_and_active_runtime_update_eligibility_are_unchanged() {
    let held = snapshot(false);
    assert!(held.sandbox.revive_eligibility().is_err());
    let mut active = native();
    assert!(!active.unpublished_recovery_candidate());
    assert!(active
        .request_runtime_update("image-v3".into(), false, NOW.into())
        .unwrap());
    assert_eq!(active.status, SandboxStatus::Active);
}
