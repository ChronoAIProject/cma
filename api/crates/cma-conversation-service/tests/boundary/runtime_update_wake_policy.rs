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

#[test]
fn runtime_wake_hint_keeps_utf8_byte_limit_and_control_refusals() {
    use cma_conversation_service::runtime_update_wake_policy::runtime_wake_hint_valid;
    assert!(runtime_wake_hint_valid("sandbox", &"é".repeat(64)));
    assert!(!runtime_wake_hint_valid("sandbox", &format!("{}a", "é".repeat(64))));
    assert!(!runtime_wake_hint_valid("sandbox", "\u{1f}"));
    assert!(!runtime_wake_hint_valid("sandbox", "before\u{7f}after"));
    assert!(!runtime_wake_hint_valid("sandbox", "before\u{85}after"));
    assert!(runtime_wake_hint_valid("sandbox", "before\u{a0}after"));
    assert!(!runtime_wake_hint_valid("", "request"));
    assert!(!runtime_wake_hint_valid("sandbox", ""));
}

#[test]
fn outbound_wake_checks_both_capacity_limits() {
    use cma_conversation_service::runtime_update_wake_policy::outbound_runtime_wake;
    assert_eq!(outbound_runtime_wake(false, 127, 128), LocalWake::Insert);
    assert_eq!(outbound_runtime_wake(false, 128, 128), LocalWake::Full);
    assert_eq!(outbound_runtime_wake(true, 128, 128), LocalWake::AlreadyQueued);
    assert_eq!(outbound_runtime_wake(false, 15, 16), LocalWake::Insert);
    assert_eq!(outbound_runtime_wake(false, 16, 16), LocalWake::Full);
}

#[test]
fn only_not_found_falls_back_after_an_http_reply() {
    use cma_conversation_service::runtime_update_wake_policy::{runtime_wake_reply, RuntimeWakeReply};
    assert_eq!(runtime_wake_reply(204), RuntimeWakeReply::Delivered);
    assert_eq!(runtime_wake_reply(404), RuntimeWakeReply::Reconcile);
    for status in [200, 400, 403, 405, 408, 429, 503] {
        assert_eq!(runtime_wake_reply(status), RuntimeWakeReply::Refused);
    }
}
