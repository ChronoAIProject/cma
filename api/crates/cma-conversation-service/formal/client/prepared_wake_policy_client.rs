use cma_conversation_service::prepared_wake_policy::{prepared_bucket_owned, prepared_handoff_available, prepared_receipt_field, prepared_receipt_fields, prepared_window_full, prepared_attempt, prepared_reply, prepared_wake_route, PreparedAttempt, WakePlan, WakeRoute};
use vstd::prelude::*;

verus! {

pub fn check_prepared_handoff_available(held: usize) {
    let last = prepared_handoff_available(1023);
    let full = prepared_handoff_available(1024);
    assert(last && !full); // checks prepared_handoff_available_rule with prepared_wake_policy_client::check_prepared_handoff_available in prepared_wake_policy::prepared_handoff_refuses_at_exact_capacity
    let observed = prepared_handoff_available(held);
    assert(observed <==> held < 1024);
}

pub fn check_prepared_bucket_owned(owned: &[u16], bucket: u16, index: usize) {
    let named = prepared_bucket_owned(&[4, 6], 6);
    let foreign = prepared_bucket_owned(&[4, 6], 5);
    assert(named && !foreign); // checks prepared_bucket_owned_rule with prepared_wake_policy_client::check_prepared_bucket_owned in prepared_wake_policy::pickup_keeps_only_exact_bucket_membership
    let empty = prepared_bucket_owned(&[], 6);
    assert(!empty);
    let observed = prepared_bucket_owned(owned, bucket);
    if index < owned.len() && owned[index] == bucket {
        assert(observed);
    }
    if !observed {
        assert(forall|i: int| 0 <= i < owned@.len() ==> #[trigger] owned@[i] != bucket);
    }
}

pub fn check_prepared_wake_route(peer: u64) {
    let direct = prepared_wake_route(WakeRoute::Peer(peer));
    let unresolved = prepared_wake_route::<u64>(WakeRoute::NoOwner);
    assert(direct == WakePlan::Forward(peer) && unresolved == WakePlan::Hold { notify: false, log_missing_owner: true }); // checks prepared_wake_route_rule with prepared_wake_policy_client::check_prepared_wake_route in prepared_wake_policy::prepared_route_keeps_exact_peer_and_local_disposition
    let local = prepared_wake_route::<u64>(WakeRoute::Local);
    let view = prepared_wake_route::<u64>(WakeRoute::NoCurrentView);
    let unrouted = prepared_wake_route::<u64>(WakeRoute::Unrouted);
    assert(local == WakePlan::Hold { notify: true, log_missing_owner: false } && view == WakePlan::Hold { notify: false, log_missing_owner: true } && unrouted == WakePlan::Hold { notify: false, log_missing_owner: false });
}

pub fn check_prepared_reply(status: u16) {
    let accepted = prepared_reply(204);
    let unsupported = prepared_reply(404);
    let backpressure = prepared_reply(429);
    assert(accepted is Accepted && unsupported is Unsupported && backpressure is Backpressure); // checks prepared_reply_rule with prepared_wake_policy_client::check_prepared_reply in prepared_wake_policy::prepared_receipt_replies_keep_distinct_retained_outcomes
    let refused = prepared_reply(200);
    assert(refused is Refused);
    let actual = prepared_reply(status);
    assert((actual is Accepted) <==> status == 204);
}

pub fn check_prepared_receipt_field() {
    proof {
        reveal_strlit("");
        reveal_strlit("a");
        reveal_strlit("\u{85}");
        assert(vstd::utf8::encode_utf8(""@).len() == 0) by (compute);
        assert(vstd::utf8::encode_utf8("a"@).len() == 1) by (compute);
    }
    let missing = prepared_receipt_field("", true);
    let optional = prepared_receipt_field("", false);
    let control = prepared_receipt_field("\u{85}", true);
    assert(!missing && optional && !control); // checks prepared_receipt_field_rule with prepared_wake_policy_client::check_prepared_receipt_field in prepared_wake_policy::prepared_receipt_fields_keep_the_original_text_boundary
    let ordinary = prepared_receipt_field("a", true);
    assert(ordinary);
}

pub fn check_prepared_window_full(attempts: u32) {
    let room = prepared_window_full(7);
    let full = prepared_window_full(8);
    assert(!room && full); // checks prepared_window_full_rule with prepared_wake_policy_client::check_prepared_window_full in prepared_wake_policy::prepared_wake_window_opens_again_at_expiry
    let observed = prepared_window_full(attempts);
    assert(observed <==> attempts >= 8);
}

pub fn check_prepared_attempt(attempts: u32, cooling: bool) {
    let last = prepared_attempt(7, false);
    let wait = prepared_attempt(8, true);
    let fresh = prepared_attempt(8, false);
    assert(last matches PreparedAttempt::Send { attempt: 8, reset_cooldown: false } && wait is Wait && fresh matches PreparedAttempt::Send { attempt: 1, reset_cooldown: true }); // checks prepared_attempt_rule with prepared_wake_policy_client::check_prepared_attempt in prepared_wake_policy::prepared_wake_window_opens_again_at_expiry
    let observed = prepared_attempt(attempts, cooling);
    assert((observed is Wait) <==> attempts >= 8 && cooling);
}

pub fn every_required_receipt_field_and_the_optional_uid_are_checked() {
    let valid_fields = ["a", "a", "a", "a", "a", "a"];
    let late_fields = ["a", "a", "a", "a", "", "a"];
    let early_fields = ["", "a", "a", "a", "a", "a"];
    let valid = prepared_receipt_fields(&valid_fields, "");
    let late = prepared_receipt_fields(&late_fields, "");
    let early = prepared_receipt_fields(&early_fields, "");
    let bad_uid = prepared_receipt_fields(&valid_fields, "\u{85}");
    proof {
        reveal_strlit("a");
        reveal_strlit("");
        reveal_strlit("\u{85}");
        assert(vstd::utf8::encode_utf8(""@).len() == 0) by (compute);
        assert(vstd::utf8::encode_utf8("a"@).len() == 1) by (compute);
        assert forall |i: int| 0 <= i < 6 implies (#[trigger] valid_fields@[i]) == "a" by {
            assert(i == 0 || i == 1 || i == 2 || i == 3 || i == 4 || i == 5);
        };
        assert(late_fields@[4] == "" && early_fields@[0] == "");
    }
    assert(valid && !late && !early && !bad_uid); // checks prepared_receipt_fields_rule with prepared_wake_policy_client::every_required_receipt_field_and_the_optional_uid_are_checked in prepared_wake_policy::every_required_receipt_field_and_the_optional_uid_are_checked
}

}
