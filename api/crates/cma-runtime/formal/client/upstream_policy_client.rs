use cma_runtime::upstream_policy::*;
use cma_runtime::enforcement::{proxy_header_rule, same_bytes};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_upstream_chunk(pending: &[u8], credential: &[u8], ended: bool) {
    let plan = plan_upstream_chunk(pending, credential, ended);
    if let UpstreamChunk::Emit { prefix, remainder } = plan {
        assert(0 < prefix@.len() <= pending@.len() && remainder@ == pending@.skip(prefix@.len() as int)); // checks upstream_chunk_plan_rule with upstream_policy_client::check_upstream_chunk in upstream_policy::upstream_plan_distinguishes_eof_wait_refusal_and_exact_prefix
        assert(prefix@ =~= pending@.take(prefix@.len() as int));
    }
    assert(plan is Finish ==> ended);
    assert(plan is AwaitMore ==> !ended);
    let finish = plan_upstream_chunk(&[], &[], true);
    let wait = plan_upstream_chunk(&[], &[], false);
    assert(finish is Finish && wait is AwaitMore);
}

pub fn check_upstream_request_header(name: &[u8]) {
    let plan = plan_upstream_request_header(Some(name));
    let connection = b"connection".as_slice();
    let overridden = plan_upstream_request_header(Some(connection));
    let end = plan_upstream_request_header(None);
    proof! {
        assert(connection@ =~= b"connection"@);
        assert(same_bytes(connection@, b"connection"@));
        assert(proxy_header_rule(connection@, (true, true)));
    }
    assert((plan is Copy ==> name@ != "x-cma-github-source-authority".spec_bytes()) && (overridden is Omit)); // checks upstream_request_header_rule with upstream_policy_client::check_upstream_request_header in upstream_policy::upstream_request_headers_omit_authority_and_force_identity_at_end
    assert(match end {
        UpstreamRequestHeader::FinalEncoding { name, value } => name@ == "accept-encoding"@ && value@ == "identity"@,
        _ => false,
    });
}

pub fn check_upstream_response_header(name: &[u8]) {
    let keep = keep_upstream_response_header(name);
    let connection = b"connection".as_slice();
    let hop = keep_upstream_response_header(connection);
    let regular = keep_upstream_response_header(&[]);
    proof! {
        assert(connection@ =~= b"connection"@);
        assert(same_bytes(connection@, b"connection"@));
        assert(proxy_header_rule(connection@, (true, true)));
    }
    assert((keep ==> name@ != b"content-length"@) && (!hop && regular)); // checks upstream_response_header_rule with upstream_policy_client::check_upstream_response_header in upstream_policy::upstream_response_headers_do_not_forward_content_length_or_hop_fields
}

}
