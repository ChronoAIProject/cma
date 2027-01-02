use cma_auth::credential_claims::*;
use vstd::prelude::*;

verus! {

pub fn check_bearer_step(length: usize, usage: BearerUse, claims: &JwtClaims) {
    use cma_auth::credential_claims::BearerInput::*;
    let first = bearer_step(length, usage, Unsplit);
    let opaque = bearer_step(length, usage, Opaque);
    let proof_header = bearer_step(length, usage, Jwt { request_proof: true, claims: None });
    let plain = bearer_step(length, usage, Jwt { request_proof: false, claims: None });
    let unread = bearer_step(length, BearerUse::Personal, Jwt { request_proof: false, claims: Some(None) });
    let ambient = bearer_step(length, BearerUse::Ambient, Jwt { request_proof: false, claims: Some(None) });
    let decoded = bearer_step(length, usage, Jwt { request_proof: false, claims: Some(Some(claims)) });
    assert(unread is Refuse); // checks bearer_step_rule with bearer_client::check_bearer_step in access_request::bearer_length_header_and_claims_determine_the_next_step
    assert(proof_header is Refuse);
    if length > 65536 {
        assert(first is Refuse && opaque is Refuse && plain is Refuse && ambient is Refuse && decoded is Refuse);
    } else {
        assert(first is Split && opaque is Verify && plain is Decode && ambient is Verify);
        let eligible = match usage {
            BearerUse::Ambient => claims.permits_ambient(),
            BearerUse::Personal => claims.permits_personal(),
        };
        assert(eligible ==> decoded is Verify);
        assert(!eligible ==> decoded is Refuse);
    }
}

}
