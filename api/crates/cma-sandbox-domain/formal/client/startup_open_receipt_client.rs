use cma_sandbox_domain::lease::startup_open_receipt::*;
use vstd::prelude::*;

verus! {

pub fn check_startup_open_receipt_step() {
    let exact = StartupOpenReceipt {
        authority_fence: 9, originating_fence: 7, runtime_generation: 11,
        operation: "admitted", conversation: "ready", effect_key: "open",
        digest: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    };
    let before_time = startup_open_receipt_step(exact, None, Some("open"));
    let bad_clock = startup_open_receipt_step(exact, Some(None), Some("open"));
    let next = startup_open_receipt_step(exact, Some(Some(0)), None);
    let accepted = startup_open_receipt_step(exact, Some(Some(0)), Some("open"));
    let foreign = startup_open_receipt_step(exact, Some(Some(0)), Some("foreign"));
    assert(before_time is ReadTime && bad_clock is Refused && next is ReadKey && accepted is Accepted && foreign is Refused); // checks startup_open_receipt_step_result with startup_open_receipt_client::check_startup_open_receipt_step in startup_open_receipt::startup_open_receipt_keeps_the_original_fence_and_order
    let stale = startup_open_receipt_step(StartupOpenReceipt { authority_fence: 6, ..exact }, None, None);
    let zero_origin = startup_open_receipt_step(StartupOpenReceipt { originating_fence: 0, ..exact }, Some(Some(1)), None);
    let zero_generation = startup_open_receipt_step(StartupOpenReceipt { runtime_generation: 0, ..exact }, None, None);
    let uppercase = startup_open_receipt_step(StartupOpenReceipt { digest: "A123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", ..exact }, None, None);
    let short = startup_open_receipt_step(StartupOpenReceipt { digest: "0123", ..exact }, None, None);
    let missing_operation = startup_open_receipt_step(StartupOpenReceipt { operation: " ", ..exact }, Some(Some(1)), None);
    let missing_conversation = startup_open_receipt_step(StartupOpenReceipt { conversation: " ", ..exact }, Some(Some(1)), None);
    assert(stale is Refused && zero_origin is Refused && zero_generation is Refused && uppercase is Refused && short is Refused && missing_operation is Refused && missing_conversation is Refused);
}

}
