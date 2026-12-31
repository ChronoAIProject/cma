use cma_conversation_service::runtime_update_wake_policy::{
    local_runtime_wake, queued_runtime_wake_target, LocalWake, OpenRuntimeUpdate,
};

#[test]
fn duplicate_runtime_wake_survives_a_full_queue() {
    assert_eq!(local_runtime_wake(true, 1024), LocalWake::AlreadyQueued);
    assert_eq!(local_runtime_wake(false, 1024), LocalWake::Full);
    assert_eq!(local_runtime_wake(false, 1023), LocalWake::Insert);
    assert_eq!(local_runtime_wake(false, usize::MAX), LocalWake::Full);
}

#[test]
fn runtime_wake_target_requires_a_queued_manual_request() {
    for (automatic, started, failed, target) in [
        (false, false, false, Some("version-2")),
        (false, false, true, None),
        (false, true, false, None),
        (true, false, false, None),
    ] {
        assert_eq!(
            queued_runtime_wake_target(Some(OpenRuntimeUpdate {
                target_version: "version-2",
                automatic,
                started,
                failed,
            })),
            target
        );
    }
    assert_eq!(queued_runtime_wake_target(None), None);
}
