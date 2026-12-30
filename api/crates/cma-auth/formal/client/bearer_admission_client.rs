use cma_auth::credential_claims::{
    bearer_header_is_valid, credential_parts, request_proof_type,
};
use vstd::prelude::*;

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

}
