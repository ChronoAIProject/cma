use cma_conversation_service::prepared_wake_policy::{
    prepared_bucket_owned, prepared_handoff_available,
};

#[test]
fn prepared_handoff_refuses_at_exact_capacity() {
    assert!(prepared_handoff_available(0));
    assert!(prepared_handoff_available(1023));
    assert!(!prepared_handoff_available(1024));
    assert!(!prepared_handoff_available(usize::MAX));
}

#[test]
fn pickup_keeps_only_exact_bucket_membership() {
    assert!(!prepared_bucket_owned(&[], 6));
    assert!(!prepared_bucket_owned(&[4, 6], 5));
    assert!(prepared_bucket_owned(&[4, 6], 4));
    assert!(prepared_bucket_owned(&[4, 6], 6));
    assert!(prepared_bucket_owned(&[8, 4, 4, u16::MAX], u16::MAX));
    assert!(!prepared_bucket_owned(&[u16::MAX], 0));
}

#[test]
fn prepared_route_keeps_exact_peer_and_local_disposition() {
    use cma_conversation_service::prepared_wake_policy::{
        prepared_wake_route, WakePlan, WakeRoute,
    };
    assert_eq!(
        prepared_wake_route(WakeRoute::Peer("owner")),
        WakePlan::Forward("owner")
    );
    assert_eq!(
        prepared_wake_route::<u64>(WakeRoute::Local),
        WakePlan::Hold {
            notify: true,
            log_missing_owner: false
        }
    );
    assert_eq!(
        prepared_wake_route::<u64>(WakeRoute::NoOwner),
        WakePlan::Hold {
            notify: false,
            log_missing_owner: true
        }
    );
    assert_eq!(
        prepared_wake_route::<u64>(WakeRoute::NoCurrentView),
        WakePlan::Hold {
            notify: false,
            log_missing_owner: true
        }
    );
    assert_eq!(
        prepared_wake_route::<u64>(WakeRoute::Unrouted),
        WakePlan::Hold {
            notify: false,
            log_missing_owner: false
        }
    );
}

#[test]
fn prepared_receipt_replies_keep_distinct_retained_outcomes() {
    use cma_conversation_service::prepared_wake_policy::{prepared_reply, PreparedReply};
    assert_eq!(prepared_reply(204), PreparedReply::Accepted);
    assert_eq!(prepared_reply(404), PreparedReply::Unsupported);
    assert_eq!(prepared_reply(429), PreparedReply::Backpressure);
    for status in [200, 400, 403, 405, 408, 503] {
        assert_eq!(prepared_reply(status), PreparedReply::Refused);
    }
}

#[test]
fn prepared_receipt_fields_keep_the_original_text_boundary() {
    use cma_conversation_service::prepared_wake_policy::prepared_receipt_field;
    assert!(prepared_receipt_field("", false));
    assert!(!prepared_receipt_field("", true));
    assert!(!prepared_receipt_field("\u{85}", false));
    assert!(prepared_receipt_field(&"é".repeat(128), true));
    assert!(!prepared_receipt_field(&format!("{}a", "é".repeat(128)), true));
}

#[test]
fn prepared_wake_window_opens_again_at_expiry() {
    use cma_conversation_service::prepared_wake_policy::{
        prepared_attempt, prepared_window_full, PreparedAttempt,
    };
    assert!(!prepared_window_full(7));
    assert!(prepared_window_full(8));
    assert_eq!(prepared_attempt(7, true), PreparedAttempt::Send { attempt: 8, reset_cooldown: false });
    assert_eq!(prepared_attempt(8, true), PreparedAttempt::Wait);
    assert_eq!(prepared_attempt(8, false), PreparedAttempt::Send { attempt: 1, reset_cooldown: true });
    assert_eq!(prepared_attempt(u32::MAX, false), PreparedAttempt::Send { attempt: 1, reset_cooldown: true });
}

#[test]
fn every_required_receipt_field_and_the_optional_uid_are_checked() {
    use cma_conversation_service::prepared_wake_policy::prepared_receipt_fields;
    let valid = prepared_receipt_fields(&["op", "r", "s", "w", "p", "i"], "");
    let late = prepared_receipt_fields(&["op", "r", "s", "w", "", "i"], "");
    let early = prepared_receipt_fields(&["", "r", "s", "w", "p", "i"], "");
    let bad_uid = prepared_receipt_fields(&["op", "r", "s", "w", "p", "i"], "bad\n");
    assert!(valid && !late && !early && !bad_uid);
}
