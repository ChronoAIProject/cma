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

pub fn check_signed_person(p: SignedPrincipal) {
    let accepted = signed_person(p);
    assert(accepted ==> !p.has_owner_turn); // checks signed_person_rule with bearer_client::check_signed_person in access_request::only_a_direct_signed_person_can_enter_proxy_and_press
    assert(accepted && p.owner is Some ==> p.owner->Some_0@ == p.subject@); // checks signed_person_rule as signed_owner with bearer_client::check_signed_person in access_request::only_a_direct_signed_person_can_enter_proxy_and_press definition of credential_claims::signed_person
    assert(accepted ==> p.kind is Some && p.kind->Some_0@ == "person"@); // checks signed_person_rule as signed_kind with bearer_client::check_signed_person in access_request::only_a_direct_signed_person_can_enter_proxy_and_press definition of credential_claims::signed_person
    assert(accepted ==> !p.has_key && !p.has_agent && !p.has_organization);
    assert(p.kind is Some && p.kind->Some_0@ == "person"@
        && (p.owner is None || p.owner->Some_0@ == p.subject@)
        && !p.has_key && !p.has_agent && !p.has_organization && !p.has_owner_turn ==> accepted);
}

}
