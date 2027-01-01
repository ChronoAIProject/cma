use cma_conversation_service::runtime_update_wake_policy::{
    outbound_runtime_wake, runtime_wake_reply, local_runtime_wake, queued_runtime_wake_target, runtime_wake_hint_valid, LocalWake, OpenRuntimeUpdate,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_local_runtime_wake(seen: bool, held: usize) {
    let duplicate = local_runtime_wake(true, 1024);
    let full = local_runtime_wake(false, 1024);
    assert(duplicate is AlreadyQueued && full is Full); // checks local_runtime_wake_rule with runtime_update_wake_policy_client::check_local_runtime_wake in runtime_update_wake_policy::duplicate_runtime_wake_survives_a_full_queue
    let last = local_runtime_wake(false, 1023);
    assert(last is Insert);
    let actual = local_runtime_wake(seen, held);
    assert((actual is AlreadyQueued) <==> seen);
    assert((actual is Insert) <==> !seen && held < 1024);
}

pub fn check_queued_runtime_wake_target(version: &str) {
    let exact = queued_runtime_wake_target(Some(OpenRuntimeUpdate {
        target_version: version, automatic: false, started: false, failed: false,
    }));
    let failed = queued_runtime_wake_target(Some(OpenRuntimeUpdate {
        target_version: version, automatic: false, started: false, failed: true,
    }));
    assert(exact matches Some(original) && original@ == version@ && failed is None); // checks queued_runtime_wake_target_rule with runtime_update_wake_policy_client::check_queued_runtime_wake_target in runtime_update_wake_policy::runtime_wake_target_requires_a_queued_manual_request
    let started = queued_runtime_wake_target(Some(OpenRuntimeUpdate {
        target_version: version, automatic: false, started: true, failed: false,
    }));
    let automatic = queued_runtime_wake_target(Some(OpenRuntimeUpdate {
        target_version: version, automatic: true, started: false, failed: false,
    }));
    assert(started is None && automatic is None);
    let missing = queued_runtime_wake_target(None);
    assert(missing is None);
}

pub fn check_runtime_wake_hint_valid(sandbox: &str, request: &str) {
    proof {
        reveal_strlit("sandbox");
        reveal_strlit("a");
        reveal_strlit("\u{85}");
        reveal_strlit("");
        assert(vstd::utf8::encode_utf8("a"@).len() == 1) by (compute);
    }
    let valid = runtime_wake_hint_valid("sandbox", "a");
    let control = runtime_wake_hint_valid("sandbox", "\u{85}");
    assert(valid && !control); // checks runtime_wake_hint_valid_rule with runtime_update_wake_policy_client::check_runtime_wake_hint_valid in runtime_update_wake_policy::runtime_wake_hint_keeps_utf8_byte_limit_and_control_refusals
    let missing = runtime_wake_hint_valid("", "request");
    let empty = runtime_wake_hint_valid("sandbox", "");
    assert(!missing && !empty);
    let actual = runtime_wake_hint_valid(sandbox, request);
    assert(actual ==> sandbox@.len() > 0 && request@.len() > 0 && request.spec_bytes().len() <= 128);
}

pub fn check_outbound_runtime_wake(pending: bool, count: usize, limit: usize) {
    let duplicate = outbound_runtime_wake(true, 128, 128);
    let full = outbound_runtime_wake(false, 128, 128);
    assert(duplicate is AlreadyQueued && full is Full); // checks outbound_runtime_wake_rule with runtime_update_wake_policy_client::check_outbound_runtime_wake in runtime_update_wake_policy::outbound_wake_checks_both_capacity_limits
    let room = outbound_runtime_wake(false, 15, 16);
    assert(room is Insert);
    let actual = outbound_runtime_wake(pending, count, limit);
    assert((actual is Insert) <==> !pending && count < limit);
}

pub fn check_runtime_wake_reply(status: u16) {
    let delivered = runtime_wake_reply(204);
    let fallback = runtime_wake_reply(404);
    let denied = runtime_wake_reply(403);
    assert(delivered is Delivered && fallback is Reconcile && denied is Refused); // checks runtime_wake_reply_rule with runtime_update_wake_policy_client::check_runtime_wake_reply in runtime_update_wake_policy::only_not_found_falls_back_after_an_http_reply
    let actual = runtime_wake_reply(status);
    assert((actual is Reconcile) <==> status == 404);
}

}
