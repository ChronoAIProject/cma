use super::*;
use crate::sandbox::custom_runtime::test_support::{custom, pause, queue, request};
use crate::sandbox::lifecycle_test_support::{agent, NOW};
use crate::sandbox::AgentStatus;

fn admission(current: &Sandbox, issued_at: i64) -> SandboxCustomRuntimeMigrationAdmission {
    let migration = request(current, 'b', "migration");
    SandboxCustomRuntimeMigrationAdmission {
        expected_current_revision: current.revision,
        basis: RuntimeMigrationAdmissionBasis {
            authority_id: "fixture-authority".into(),
            policy_id: "fixture-policy".into(),
            request_key: migration.request_key.clone(),
            identity: RuntimeMigrationIdentity::capture(current).unwrap(),
            authority_issued_at_ms: issued_at,
            authority_expires_at_ms: issued_at + 30_000,
            approved_target: migration.target_image.clone(),
            source_runtime: current.retained_runtime_binding().cloned(),
            clearance: RuntimeMigrationClearance::Paused,
            admitted_at: NOW.into(),
            previous_request_keys: Vec::new(),
            earlier_admissions: Vec::new(),
        },
        migration,
        restart_failed: false,
    }
}

#[test]
fn custom_migration_replays_before_validating_live_admission() {
    let current = custom();
    let issued_at = crate::seconds_from_rfc3339(NOW).unwrap() as i64 * 1000;
    let admission = admission(&current, issued_at);
    let issue = |_| panic!("expired admission and replay must not issue a lease");
    assert!(matches!(
        apply_custom_runtime_migration(&current, &[], &admission, issue),
        Err(SandboxStoreError::InvalidTransaction(_))
    ));
    assert!(current.lifecycle.custom_runtime.is_none());
    assert!(current.operation_lease().is_none());

    let mut historical = current;
    assert_eq!(
        queue(&mut historical, 'b', "migration"),
        admission.migration
    );
    historical
        .lifecycle
        .custom_runtime
        .as_mut()
        .unwrap()
        .admission_basis = Some(Box::new(admission.basis.clone()));
    assert!(matches!(
        apply_custom_runtime_migration(&historical, &[], &admission, issue),
        Ok(SandboxMaintenanceApplication::Complete(
            super::super::SandboxMaintenanceOutcome::AlreadyScheduled
        ))
    ));
    let retry = SandboxCustomRuntimeMigrationAdmission {
        restart_failed: true,
        ..admission
    };
    assert!(matches!(
        apply_custom_runtime_migration(&historical, &[], &retry, issue),
        Err(SandboxStoreError::InvalidTransaction(_))
    ));
    assert!(historical.operation_lease().is_none());
}

#[test]
fn paused_custom_migration_reserves_same_image_revival_and_exact_target() {
    let mut current = custom();
    pause(&mut current);
    let pause = current.operation_lease().unwrap();
    let mut child = agent("agt_paused", "retained-conversation", 1);
    child.sandbox_id = current.id.clone();
    child.owner = current.owner.clone();
    child.status = AgentStatus::Paused;
    child.conversation.runtime_generation = current
        .retained_runtime_binding()
        .unwrap()
        .provision_generation;
    let mut parked = pause.clone();
    parked.op_fence = pause.op_fence + 17;
    child.hydrate_operation_lease(Some(parked.clone()));
    assert!(!crate::sandbox::runtime_update_agents_are_idle(
        std::slice::from_ref(&child)
    ));
    let issued_at = runtime_migration_now_ms().unwrap();
    let admission = admission(&current, issued_at);
    let mut unrelated = child.clone();
    let mut other_operation = parked.clone();
    other_operation.op_id = "another-pause".into();
    unrelated.hydrate_operation_lease(Some(other_operation));
    let mut superseded = child.clone();
    superseded.hydrate_operation_lease(parked.take_over("another-member".into(), issued_at));
    let mut pending_cleanup = child.clone();
    pending_cleanup.work.cleanup_not_before = Some(NOW.into());
    for blocked in [unrelated, superseded, pending_cleanup] {
        assert!(matches!(
            apply_custom_runtime_migration(&current, &[blocked], &admission, |_| {
                panic!("ineligible Agent must leave parent custody unchanged")
            }),
            Err(SandboxStoreError::Conflict)
        ));
    }
    let lease = ActiveOpLease::successor(
        current.operation_lease(),
        "fixture-revive".into(),
        MajorOpKind::ReviveSandbox,
        "fixture-member".into(),
        issued_at,
    )
    .unwrap();
    let application = apply_custom_runtime_migration(
        &current,
        std::slice::from_ref(&child),
        &admission,
        |kind| {
            assert_eq!(kind, MajorOpKind::ReviveSandbox);
            Ok(lease.clone())
        },
    )
    .unwrap();
    let SandboxMaintenanceApplication::Persist {
        expected_revision,
        sandbox,
        event,
    } = application
    else {
        panic!("qualified admission must persist the first operation");
    };
    assert_eq!(expected_revision, current.revision);
    assert_eq!(sandbox.revision, current.revision + 1);
    assert_eq!(sandbox.status, SandboxStatus::Reviving);
    assert_eq!(
        event,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Paused,
            to: SandboxStatus::Reviving,
        }
    );
    assert_eq!(sandbox.in_flight_operation(), Some(&lease));
    assert_eq!(child.operation_lease(), Some(&parked));
    assert_eq!(sandbox.lifecycle.home, current.lifecycle.home);
    assert_eq!(
        sandbox.retained_runtime_binding(),
        current.retained_runtime_binding()
    );
    assert_eq!(
        sandbox.pending_followup_update(),
        Some(admission.migration.target_image.as_str())
    );
    assert!(sandbox.admitted_runtime_update_target().is_none());
    assert!(admission.is_replay(&sandbox).unwrap());
}
