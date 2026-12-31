use cma_sandbox_ops::reconciliation_direct_attempt_rules::*;

#[test]
fn identity_and_lifecycle_are_exact() {
    use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};

    assert!(qualified_direct_sandbox(true, "requested", "requested"));
    assert!(!qualified_direct_sandbox(false, "requested", "requested"));
    assert!(!qualified_direct_sandbox(true, "foreign", "requested"));
    assert!(direct_update_paused(SandboxStatus::Paused));
    assert!(!direct_update_paused(SandboxStatus::Active));
    assert!(!direct_update_paused(SandboxStatus::Pausing));
    assert!(direct_pause_in_flight(Some(MajorOpKind::PauseSandbox)));
    assert!(!direct_pause_in_flight(None));
    assert!(!direct_pause_in_flight(Some(MajorOpKind::ReviveSandbox)));
    assert!(direct_binding_hold(true, false));
    assert!(!direct_binding_hold(true, true));
    assert!(!direct_binding_hold(false, false));
    assert!(!direct_binding_hold(false, true));
}

#[test]
fn placement_must_contain_the_queued_bucket() {
    for bucket in [0, 7, 1023] {
        assert!(direct_bucket_assigned(&[0, 7, 1023], bucket));
    }
    assert!(!direct_bucket_assigned(&[], 0));
    assert!(!direct_bucket_assigned(&[0, 7, 1023], 8));
}

#[test]
fn direct_store_routes_keep_the_stage_specific_result() {
    use DirectScheduleFailure::*;
    use DirectStoreFailure::*;

    for (failure, read, recovery, schedule) in [
        (
            Conflict,
            ("store_error", true),
            "lost_revive_conflict",
            RecheckOwnership,
        ),
        (
            Missing,
            ("store_error", true),
            "lost_revive_unavailable",
            Finished,
        ),
        (
            Unavailable,
            ("store_unavailable", false),
            "lost_revive_unavailable",
            DeferUnavailable,
        ),
        (
            Other,
            ("store_error", true),
            "lost_revive_unavailable",
            Refused,
        ),
    ] {
        assert_eq!(direct_read_failure(failure), read);
        assert_eq!(direct_recovery_failure(Some(failure)), recovery);
        assert_eq!(direct_schedule_failure(failure), schedule);
    }
    assert_eq!(direct_recovery_failure(None), "lost_revive_unavailable");
}

#[test]
fn direct_store_projection_preserves_actual_dispositions() {
    use cma_sandbox_ops::reconciliation_direct_attempt::direct_store_failure;
    use layer2_core::sandbox::store::SandboxStoreError;

    assert_eq!(
        direct_store_failure(&SandboxStoreError::Conflict),
        DirectStoreFailure::Conflict
    );
    for error in super::retained_control::sandbox_store_errors_except_conflict() {
        let expected = match error {
            SandboxStoreError::NotFound => DirectStoreFailure::Missing,
            SandboxStoreError::Unavailable(_) => DirectStoreFailure::Unavailable,
            _ => DirectStoreFailure::Other,
        };
        assert_eq!(direct_store_failure(&error), expected, "{error:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn direct_attempt_preserves_placement_spend_and_store_order() {
    use cma_sandbox_domain::placement::WorkScope;
    use cma_sandbox_ops::{
        reconciliation_binding_holds::BindingHolds,
        reconciliation_direct_attempt::attempt_direct_runtime_update,
        reconciliation_direct_update::{DirectAttemptOutcome, DirectUpdateQueue},
    };
    use layer2_core::{sandbox::store::InMemorySandboxStore, SandboxId};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::SystemTime;
    use tokio::time::Instant;

    let store = InMemorySandboxStore::default();
    let holds = BindingHolds::default();
    let now = Instant::now();
    let id = SandboxId("sandbox-direct".into());
    let entry = || {
        let mut queue = DirectUpdateQueue::default();
        queue.ingest([(id.clone(), "update".into())], now);
        queue.pop_ready(now).unwrap()
    };
    let calls = AtomicUsize::new(0);
    fn scope(_: &()) -> Option<WorkScope<'_>> {
        None
    }
    let result = attempt_direct_runtime_update(
        &store,
        &holds,
        |_| None,
        scope,
        async { panic!("spend read before placement") },
        &mut entry(),
        (SystemTime::UNIX_EPOCH, now),
    )
    .await;
    assert!(matches!(result, DirectAttemptOutcome::Dropped));

    let result = attempt_direct_runtime_update(
        &store,
        &holds,
        |observed| {
            assert_eq!(observed, &id);
            calls.fetch_add(1, Ordering::SeqCst);
            Some(None)
        },
        scope,
        async {
            assert_eq!(calls.load(Ordering::SeqCst), 1);
            true
        },
        &mut entry(),
        (SystemTime::UNIX_EPOCH, now),
    )
    .await;
    assert!(matches!(result, DirectAttemptOutcome::Deferred { .. }));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let result = attempt_direct_runtime_update(
        &store,
        &holds,
        |_| Some(None),
        scope,
        async { false },
        &mut entry(),
        (SystemTime::UNIX_EPOCH, now),
    )
    .await;
    assert!(matches!(result, DirectAttemptOutcome::Completed));
}
