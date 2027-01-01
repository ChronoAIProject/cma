use cma_sandbox_adapter::hosted_provider_ownership_recovery_policy::*;
use vstd::prelude::*;

verus! {

pub fn reply_chunk(retained: usize, incoming: usize) {
    let result = ownership_reply_chunk_fits(retained, incoming);
    let exact = ownership_reply_chunk_fits(4095, 1);
    let overflow = ownership_reply_chunk_fits(4095, 2);
    let full = ownership_reply_chunk_fits(4096, 1);
    let empty = ownership_reply_chunk_fits(usize::MAX, 0);
    assert(result == (incoming == 0 || retained as int + incoming as int <= 4096) && exact && !overflow && !full && empty); // checks ownership_reply_chunk_rule with hosted_ownership_recovery::reply_chunk in hosted_ownership_recovery::ownership_http_status_and_chunk_limit_preserve_boundaries
}

pub fn reply_success(status: u16) {
    let result = ownership_reply_success(status);
    let first = ownership_reply_success(200);
    let last = ownership_reply_success(299);
    let before = ownership_reply_success(199);
    let after = ownership_reply_success(300);
    assert(result == (200 <= status <= 299) && first && last && !before && !after); // checks ownership_reply_success_rule with hosted_ownership_recovery::reply_success in hosted_ownership_recovery::ownership_http_status_and_chunk_limit_preserve_boundaries
}

pub fn sandbox_response(path: &str, watermark: &str, status: u16) {
    let result = sandbox_ownership_response(path, watermark, status);
    proof { reveal_strlit("watermark"); reveal_strlit("confirm"); }
    let missing = sandbox_ownership_response("watermark", "watermark", 404);
    let ordinary = sandbox_ownership_response("confirm", "watermark", 404);
    let good = sandbox_ownership_response("confirm", "watermark", 299);
    assert((match result { // checks sandbox_ownership_response_rule with hosted_ownership_recovery::sandbox_response in hosted_ownership_recovery::only_watermark_missing_has_its_original_typed_refusal
        SandboxOwnershipResponse::Accept => 200 <= status <= 299,
        SandboxOwnershipResponse::WatermarkUnavailable => status == 404 && path@ == watermark@,
        SandboxOwnershipResponse::Refuse => !(200 <= status <= 299) && !(status == 404 && path@ == watermark@),
    }) && missing is WatermarkUnavailable && ordinary is Refuse && good is Accept);
}

pub fn committed_identity(observed: CommittedReceiverIdentity<'_>, committed: CommittedReceiverIdentity<'_>) {
    let result = committed_receiver_identity_matches(observed, committed);
    let original = CommittedReceiverIdentity { sandbox: "sandbox", generation: 2, home: "home", boot: "boot" };
    let exact = committed_receiver_identity_matches(original, original);
    let changed = committed_receiver_identity_matches(CommittedReceiverIdentity { generation: 3, ..original }, original);
    assert(result == ((observed.sandbox@, observed.generation, observed.home@, observed.boot@) == (committed.sandbox@, committed.generation, committed.home@, committed.boot@)) && exact && !changed); // checks committed_receiver_identity_rule with hosted_ownership_recovery::committed_identity in hosted_ownership_recovery::committed_successor_requires_all_four_identity_coordinates
}

}
