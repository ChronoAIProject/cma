use cma_runtime_wire::fenced::*;
use vstd::prelude::*;

verus! {

pub fn check_request_identity() {
    let raw = FencedRequest::<u8, (), ()> {
        authority_fence: 19, request: 7, provenance: None, startup_access_tool: None,
    };
    let identity = raw.request_identity();
    assert(request_view(&identity) == (19u64, &7u8)); // checks request_identity with check_request_identity in fenced_evidence::request_and_reply_evidence_preserve_their_own_fences_and_payloads
    let parts = identity.parts();
    assert(parts == (19u64, &7u8)); // checks request_parts with check_request_identity in fenced_evidence::request_and_reply_evidence_preserve_their_own_fences_and_payloads
}

pub fn check_reply_evidence() {
    let raw = FencedReceipt::<u8, ()> {
        authority_fence: 18, receipt: 8, runtime_status: None,
    };
    let evidence = raw.reply_evidence();
    assert(reply_view(&evidence) == (18u64, &8u8)); // checks reply_evidence with check_reply_evidence in fenced_evidence::request_and_reply_evidence_preserve_their_own_fences_and_payloads
    let parts = evidence.parts();
    assert(parts == (18u64, &8u8)); // checks reply_parts with check_reply_evidence in fenced_evidence::request_and_reply_evidence_preserve_their_own_fences_and_payloads
}

}
