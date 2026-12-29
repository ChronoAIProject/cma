use cma_core_store::agent_access_requests::owner_authority::*;
use vstd::prelude::*;

verus! {

pub fn check_owner_authority() {
    let personal: &[u8] = &[b'p', b'e', b'r', b's', b'o', b'n', b'a', b'l', b':', b'o'];
    assert forall |i: int| 0 <= i < personal@.len() implies !encoded_control_at(personal@, i) by {
        assert(0 <= i <= 9);
    }
    assert forall |i: int| 0 <= i < PERSONAL_PREFIX@.len() implies personal@[i] == PERSONAL_PREFIX@[i] by {
        assert(0 <= i <= 8);
    }
    let accepted = owner_authority_allows(1, None, false, personal);
    let delegated = owner_authority_allows(1, Some(0), false, personal);
    let replay = owner_authority_allows(1, None, true, personal);
    let revoked = owner_authority_allows(0, None, false, personal);
    let empty = owner_authority_allows(1, None, false, &PERSONAL_PREFIX);
    assert(accepted && !delegated && !replay && !revoked && !empty); // checks owner_authority_matches with agent_access_owner_authority_client::check_owner_authority in agent_access_owner_authority::owner_authority_preserves_policy_and_retained_credential_grammar
}

pub fn check_authority_control_bytes() {
    let text: &[u8] = &[0xe4, 0xb8, 0xad];
    assert forall |i: int| 0 <= i < text@.len() implies !encoded_control_at(text@, i) by {
        assert(i == 0 || i == 1 || i == 2);
    }
    let clean = is_control_free(text);
    let ascii_bytes: &[u8] = &[b'a', 31];
    let unicode_bytes: &[u8] = &[194, 159];
    let del_bytes: &[u8] = &[127];
    assert(encoded_control_at(ascii_bytes@, 1));
    assert(encoded_control_at(unicode_bytes@, 0));
    assert(encoded_control_at(del_bytes@, 0));
    let ascii = is_control_free(ascii_bytes);
    let unicode = is_control_free(unicode_bytes);
    let del = is_control_free(del_bytes);
    assert(clean && !ascii && !unicode && !del); // checks control_free_text with agent_access_owner_authority_client::check_authority_control_bytes in agent_access_owner_authority::owner_authority_preserves_policy_and_retained_credential_grammar
}

pub fn check_authority_prefix() {
    let with_suffix = begins_with(&[1, 2, 3], &[1, 2]);
    let different = begins_with(&[1, 3, 2], &[1, 2]);
    let truncated = begins_with(&[1], &[1, 2]);
    assert(with_suffix && !different && !truncated); // checks authority_prefix_matches with agent_access_owner_authority_client::check_authority_prefix in agent_access_owner_authority::owner_authority_preserves_policy_and_retained_credential_grammar
}

pub fn check_api_identifier() {
    let mut bytes = [b'a'; 76];
    bytes[74] = b':';
    assert forall |i: int| 10 <= i < 74 implies bytes@[i] == b'a' by {}
    let accepted = has_api_identifier(&bytes);
    bytes[73] = b'F';
    assert(bytes@[73] == b'F');
    let wrong = has_api_identifier(&bytes);
    let short = has_api_identifier(&[b'a', b':', b'1']);
    assert(accepted && !wrong && !short); // checks owner_api_identifier with agent_access_owner_authority_client::check_api_identifier in agent_access_owner_authority::owner_authority_preserves_policy_and_retained_credential_grammar
}

pub fn check_positive_decimal() {
    proof { reveal_with_fuel(numeral_value, 5); }
    let numeral: &[u8] = &[b'+', b'0', b'1'];
    assert forall |i: int| 1 <= i < numeral@.len() implies decimal_digit(numeral@[i]) by {
        assert(i == 1 || i == 2);
    }
    let one = positive_decimal_at(numeral, 0);
    let zero = positive_decimal_at(&[b'0'], 0);
    let invalid_bytes: &[u8] = &[b'1', b':'];
    assert(!decimal_digit(invalid_bytes@[1]));
    let invalid = positive_decimal_at(invalid_bytes, 0);
    let empty = positive_decimal_at(&[b'+'], 0);
    assert(one && !zero && !invalid && !empty); // checks positive_u64_decimal_suffix with agent_access_owner_authority_client::check_positive_decimal in agent_access_owner_authority::owner_authority_preserves_policy_and_retained_credential_grammar
}

}
