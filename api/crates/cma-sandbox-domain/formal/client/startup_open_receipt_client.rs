use cma_sandbox_domain::lease::startup_open_receipt::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_startup_open_receipt_step(digest: &str, operation: &str, conversation: &str, effect: &str, other: &str)
    requires
        digest.spec_bytes().len() == 64,
        forall |i: int| 0 <= i < digest.spec_bytes().len() ==> startup_open_digest_byte(#[trigger] digest.spec_bytes()[i]),
        cma_types::resource_access::has_non_whitespace(operation@),
        cma_types::resource_access::has_non_whitespace(conversation@),
        effect@ != other@,
{
    let exact = StartupOpenReceipt {
        authority_fence: 9, originating_fence: 7, runtime_generation: 11,
        operation, conversation, effect_key: effect, digest,
    };
    let before_time = startup_open_receipt_step(exact, None, Some(effect));
    let bad_clock = startup_open_receipt_step(exact, Some(None), Some(effect));
    let next = startup_open_receipt_step(exact, Some(Some(0)), None);
    let accepted = startup_open_receipt_step(exact, Some(Some(0)), Some(effect));
    let foreign = startup_open_receipt_step(exact, Some(Some(0)), Some(other));
    assert(before_time is ReadTime && bad_clock is Refused && next is ReadKey && accepted is Accepted && foreign is Refused); // checks startup_open_receipt_step_result with startup_open_receipt_client::check_startup_open_receipt_step in startup_open_receipt::startup_open_receipt_keeps_the_original_fence_and_order
    let stale = startup_open_receipt_step(StartupOpenReceipt { authority_fence: 6, ..exact }, None, None);
    let zero_origin = startup_open_receipt_step(StartupOpenReceipt { originating_fence: 0, ..exact }, Some(Some(1)), None);
    let zero_generation = startup_open_receipt_step(StartupOpenReceipt { runtime_generation: 0, ..exact }, None, None);
    assert(stale is Refused && zero_origin is Refused && zero_generation is Refused);
}

}
