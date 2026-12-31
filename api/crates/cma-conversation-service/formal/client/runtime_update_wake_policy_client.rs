use cma_conversation_service::runtime_update_wake_policy::{
    local_runtime_wake, queued_runtime_wake_target, runtime_wake_hint_valid, LocalWake, OpenRuntimeUpdate,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_local_runtime_wake(seen: bool, held: usize) {
    let duplicate = local_runtime_wake(true, 1024);
    let full = local_runtime_wake(false, 1024);
    assert(duplicate is AlreadyQueued && full is Full); // checks local_runtime_wake_rule with check_local_runtime_wake in runtime_update_wake_policy::duplicate_runtime_wake_survives_a_full_queue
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
    assert(exact matches Some(original) && original@ == version@ && failed is None); // checks queued_runtime_wake_target_rule with check_queued_runtime_wake_target in runtime_update_wake_policy::runtime_wake_target_requires_a_queued_manual_request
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
    assert(valid && !control); // checks runtime_wake_hint_valid_rule with check_runtime_wake_hint_valid in runtime_update_wake_policy::runtime_wake_hint_keeps_utf8_byte_limit_and_control_refusals
    let missing = runtime_wake_hint_valid("", "request");
    let empty = runtime_wake_hint_valid("sandbox", "");
    assert(!missing && !empty);
    let actual = runtime_wake_hint_valid(sandbox, request);
    assert(actual ==> sandbox@.len() > 0 && request@.len() > 0 && request.spec_bytes().len() <= 128);
}

}
