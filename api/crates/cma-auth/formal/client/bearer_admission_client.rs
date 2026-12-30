use cma_auth::credential_claims::{
    bearer_decode_plan, bearer_header_is_valid, bearer_metadata_allowed, credential_parts,
    request_proof_type, BearerDecodePlan, BearerPurpose, JwtClaims, ParsedBearer, TokenType,
};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn check_bearer_header(value: &[u8], duplicate: bool) {
    let accepted = bearer_header_is_valid(value, duplicate);
    let exact = bearer_header_is_valid(b"bEaReR ~", false);
    let repeated = bearer_header_is_valid(b"Bearer token", true);
    let empty = bearer_header_is_valid(b"Bearer ", false);
    let double_space = bearer_header_is_valid(b"Bearer  token", false);
    let bad_scheme = bearer_header_is_valid(b"Key token", false);
    let obs_text = bearer_header_is_valid(&[66, 101, 97, 114, 101, 114, 32, 128], false);
    assert((accepted ==> !duplicate && value@.len() >= 8
        && value@[6] == b' '
        && forall|i: int| 7 <= i < value@.len() ==> 33 <= #[trigger] value@[i] <= 126)
        && exact && !repeated && !empty && !double_space && !bad_scheme && !obs_text); // checks bearer_header_rule with check_bearer_header in bearer_admission::header_requires_exact_bearer_scheme_and_visible_credential
}

pub fn check_request_proof_type(value: Option<&str>) {
    let result = request_proof_type(value);
    let exact = request_proof_type(Some("nyxid-resource-request+jwt"));
    let near = request_proof_type(Some("nyxid-resource-request"));
    let absent = request_proof_type(None);
    proof {
        reveal_strlit("nyxid-resource-request+jwt");
        reveal_strlit("nyxid-resource-request");
    }
    assert((result ==> (value matches Some(label) && label@ == "nyxid-resource-request+jwt"@))
        && exact && !near && !absent); // checks request_proof_type_rule with check_request_proof_type in bearer_admission::request_proof_requires_the_full_provider_label
}

pub fn check_credential_parts(bytes: &[u8]) {
    let result = credential_parts(bytes);
    let exact = credential_parts(b"a.bc.def");
    let empty = credential_parts(b"..");
    let one_dot = credential_parts(b"a.b");
    let three_dots = credential_parts(b"a.b.c.d");
    assert((result matches Some((first, second)) ==> first < second < bytes@.len()
        && bytes@[first as int] == b'.' && bytes@[second as int] == b'.')
        && exact == Some((1usize, 4usize)) && empty == Some((0usize, 1usize))
        && one_dot is None && three_dots is None); // checks credential_parts_rule with check_credential_parts in bearer_admission::compact_token_requires_two_exact_dot_positions
}


pub fn check_bearer_plan(token: &str) {
    let observed = bearer_decode_plan(BearerPurpose::IndependentCommand, token);
    let key = bearer_decode_plan(BearerPurpose::IndependentCommand, "nyxid_ag_key");
    let legacy = bearer_decode_plan(BearerPurpose::IndependentCommand, "nyx_key");
    let personal_key = bearer_decode_plan(BearerPurpose::Personal, "nyxid_ag_key");
    let opaque = bearer_decode_plan(BearerPurpose::IndependentCommand, "opaque");
    proof {
        reveal_strlit("nyxid_ag_key");
        reveal_strlit("nyx_key");
        reveal_strlit("opaque");
        use vstd::utf8::{is_ascii_chars, is_ascii_chars_encode_utf8};
        assert(is_ascii_chars("nyxid_ag_key"@));
        assert(is_ascii_chars("nyx_key"@));
        assert(is_ascii_chars("opaque"@));
        is_ascii_chars_encode_utf8("nyxid_ag_key"@);
        is_ascii_chars_encode_utf8("nyx_key"@);
        is_ascii_chars_encode_utf8("opaque"@);
        assert("nyxid_ag_key".spec_bytes() =~= seq![110u8, 121, 120, 105, 100, 95, 97, 103, 95, 107, 101, 121]);
        assert("nyx_key".spec_bytes() =~= seq![110u8, 121, 120, 95, 107, 101, 121]);
        assert("opaque".spec_bytes() =~= seq![111u8, 112, 97, 113, 117, 101]);
    }
    assert((observed is Refuse <==> token.spec_bytes().len() > 65536)
        && key is AgentKey && legacy is AgentKey && personal_key is Inspect && opaque is Inspect); // checks bearer_decode_plan_rule with check_bearer_plan in bearer_admission::bearer_preparse_routes_only_bounded_agent_keys
}

pub fn check_metadata_policy() {
    let opaque = ParsedBearer::Opaque;
    let unreadable = ParsedBearer::UnreadableClaims;
    let proof = ParsedBearer::RequestProof;
    let session = ParsedBearer::Claims(JwtClaims { token_type: TokenType::Access, restricted: 0 });
    let service = ParsedBearer::Claims(JwtClaims { token_type: TokenType::Access, restricted: 256 });
    let ambient_opaque = bearer_metadata_allowed(BearerPurpose::Ambient, &opaque);
    let personal_opaque = bearer_metadata_allowed(BearerPurpose::Personal, &opaque);
    let command_opaque = bearer_metadata_allowed(BearerPurpose::IndependentCommand, &opaque);
    let ambient_unreadable = bearer_metadata_allowed(BearerPurpose::Ambient, &unreadable);
    let personal_unreadable = bearer_metadata_allowed(BearerPurpose::Personal, &unreadable);
    let ambient_proof = bearer_metadata_allowed(BearerPurpose::Ambient, &proof);
    let ambient_service = bearer_metadata_allowed(BearerPurpose::Ambient, &service);
    let personal_service = bearer_metadata_allowed(BearerPurpose::Personal, &service);
    let command = bearer_metadata_allowed(BearerPurpose::IndependentCommand, &session);
    assert(ambient_opaque && personal_opaque && !command_opaque
        && ambient_unreadable && !personal_unreadable && !ambient_proof
        && ambient_service && !personal_service && command); // checks bearer_metadata_rule with check_metadata_policy in bearer_admission::metadata_policy_keeps_each_authority_distinct
}

}
