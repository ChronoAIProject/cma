use super::*;
use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::lifecycle_test_support::NOW;
use crate::sandbox::runtime_update_lifecycle_tests::successor;
use crate::sandbox::{SandboxStatus, TypedFailure};

#[test]
fn parked_failed_update_can_earn_fresh_proof_but_pending_update_cannot() {
    let mut sandbox = crate::sandbox::runtime_update_test_support::native();
    sandbox
        .request_runtime_update("image-next".into(), false, NOW.into())
        .unwrap();
    let lease = successor(&sandbox, MajorOpKind::UpdateSandboxImage);
    sandbox
        .begin_image_rotation("image-next".into(), NOW.into(), lease.clone())
        .unwrap();
    let store = InMemorySandboxStore::default();
    let id = sandbox.id.clone();
    let at_ms = i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1000;
    // Projection unit fixture: model transitions construct authority, without
    // using a generic persistence API to bypass store admission.
    store.lock().domain.sandboxes.insert(id.clone(), sandbox.clone());
    assert!(store
        .runtime_activity_quiet_proof_fixture(&id, at_ms)
        .is_err());
    sandbox
        .park_failed_runtime_update(
            TypedFailure {
                class: "runtime_update_failed".into(),
                detail: "fixture".into(),
            },
            &lease,
            NOW.into(),
        )
        .unwrap();
    assert_eq!(
        sandbox.in_flight_operation().unwrap().phase,
        OpExecPhase::FencingRollback
    );
    sandbox.lifecycle.home_recovery = None;
    sandbox
        .transition(SandboxStatus::Active, NOW.into(), None)
        .unwrap();
    store.lock().domain.sandboxes.insert(id.clone(), sandbox.clone());
    let proof = store
        .runtime_activity_quiet_proof_fixture(&id, at_ms)
        .unwrap();
    validate_in_memory(&store.lock(), &id, &proof, at_ms).unwrap();
    // Owner replay cannot reopen rollback custody. A new numbered admission
    // invalidates the earlier proof as soon as the state becomes busy again.
    let parked = sandbox.clone();
    assert!(sandbox
        .request_runtime_update("image-next".into(), false, NOW.into())
        .is_err());
    assert_eq!(sandbox, parked);
    sandbox.lifecycle.runtime_update.as_mut().unwrap().request = None;
    sandbox
        .request_runtime_update("image-other".into(), false, NOW.into())
        .unwrap();
    let next = successor(&sandbox, MajorOpKind::UpdateSandboxImage);
    sandbox
        .begin_image_rotation("image-other".into(), NOW.into(), next)
        .unwrap();
    store.lock().domain.sandboxes.insert(id.clone(), sandbox);
    assert!(validate_in_memory(&store.lock(), &id, &proof, at_ms).is_err());
    assert!(store
        .runtime_activity_quiet_proof_fixture(&id, at_ms)
        .is_err());
}

#[test]
fn memory_snapshot_refuses_stale_revision_and_current_session() {
    let sandbox = crate::sandbox::runtime_update_test_support::native();
    let id = sandbox.id.clone();
    let store = InMemorySandboxStore::default();
    store.lock().domain.sandboxes.insert(id.clone(), sandbox);
    let at_ms = i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1000;
    let proof = store
        .runtime_activity_quiet_proof_fixture(&id, at_ms)
        .unwrap();
    validate_in_memory(&store.lock(), &id, &proof, at_ms).unwrap();
    store.lock().domain.sandboxes.get_mut(&id).unwrap().revision += 1;
    assert!(validate_in_memory(&store.lock(), &id, &proof, at_ms).is_err());
    store.lock().domain.sandbox_sessions.insert(
        (id.clone(), "fixture-session".into()),
        "2026-09-05T01:00:00Z".into(),
    );
    assert!(store
        .runtime_activity_quiet_proof_fixture(&id, at_ms)
        .is_err());
}
