use super::*;

#[tokio::test]
async fn maintenance_deadlines_use_store_time_and_preserve_request_history() {
    use super::super::transactions::store_clock_ms;
    use crate::sandbox::lifecycle::ActiveOpLease;
    use crate::sandbox::store::InactivityPauseCause;

    for event_at in ["2026-09-05T01:00:00Z", "2099-01-01T00:00:00Z"] {
        for kind in [MajorOpKind::PauseSandbox, MajorOpKind::UpdateSandboxImage] {
            let store = InMemorySandboxStore::default();
            let mut before = crate::sandbox::runtime_update_test_support::native();
            if kind == MajorOpKind::UpdateSandboxImage {
                assert!(before
                    .request_runtime_update(TARGET_IMAGE.into(), false, NOW.into())
                    .unwrap());
            }
            assert!(store
                .lock()
                .sandboxes
                .insert(before.id.clone(), before.clone())
                .is_none());

            let start = store_clock_ms().unwrap();
            let outcome = match kind {
                MajorOpKind::PauseSandbox => {
                    let mut request = pause_request(&before.id);
                    request.requested_at = event_at.into();
                    request.cause = InactivityPauseCause::PlatformSpendStop;
                    request.pause_after_seconds = 0;
                    store.schedule_inactivity_pause(request).await.unwrap()
                }
                MajorOpKind::UpdateSandboxImage => {
                    let mut request = rotation_request(&before.id, TARGET_IMAGE);
                    request.requested_at = event_at.into();
                    store.schedule_image_rotation(request).await.unwrap()
                }
                _ => unreachable!(),
            };
            let finish = store_clock_ms().unwrap();
            assert_eq!(outcome, SandboxMaintenanceOutcome::Scheduled);
            let after = store.get_sandbox(&before.id).await.unwrap().unwrap();
            let lease = after.in_flight_operation().unwrap();
            before.validate_operation_successor(lease, kind).unwrap();
            let lease_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).unwrap();
            let deadline_ms = i64::try_from(kind.hard_deadline().as_millis()).unwrap();
            assert!((start + lease_ms..=finish + lease_ms).contains(&lease.lease_until_ms));
            assert!((start + deadline_ms..=finish + deadline_ms).contains(&lease.deadline_at_ms));
            assert_eq!(after.updated_at, event_at);
            let events = store.sandbox_events(&before.id, 0, 10).await.unwrap();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].appended_at, event_at);
        }
    }
}
