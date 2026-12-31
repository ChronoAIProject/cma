use cma_sandbox_adapter::connection::{metadata_chunk_fits, metadata_reply_allowed, metadata_token_allowed};
use vstd::prelude::*;

verus! {

pub fn check_metadata_reply(status: u16, flavor: Option<&str>, size: Option<u64>) {
    let result = metadata_reply_allowed(status, flavor, size);
    let ghost trusted_header = match flavor {
        Some(name) => name@ == seq!['G', 'o', 'o', 'g', 'l', 'e'],
        None => false,
    };
    proof {
        reveal_strlit("Google");
        assert("Google"@ =~= seq!['G', 'o', 'o', 'g', 'l', 'e']);
    }
    let ghost expected = 200 <= status < 300 && trusted_header
        && match size { None => true, Some(bytes) => bytes < 65_537 };
    assert(result == expected); // checks metadata_reply_rule with check_metadata_reply in metadata_token_policy_preserves_size_lease_and_header_edges
    let upper_status = metadata_reply_allowed(299, Some("Google"), Some(65_536));
    let redirect = metadata_reply_allowed(300, Some("Google"), Some(65_536));
    let oversized = metadata_reply_allowed(200, Some("Google"), Some(65_537));
    let absent_flavor = metadata_reply_allowed(200, None, None);
    assert(upper_status && !redirect && !oversized && !absent_flavor);
}

pub fn check_metadata_chunk(retained: usize, incoming: usize) {
    let result = metadata_chunk_fits(retained, incoming);
    assert(result == (retained <= 65_536 && incoming as int <= 65_536 - retained as int)); // checks metadata_chunk_rule with check_metadata_chunk in metadata_token_policy_preserves_size_lease_and_header_edges
    let exact = metadata_chunk_fits(65_535, 1);
    let oversized = metadata_chunk_fits(65_536, 1);
    let overflow = metadata_chunk_fits(usize::MAX, 1);
    assert(exact && !oversized && !overflow);
}

pub fn check_metadata_token(kind: &str, expiry: u64, token: &[u8]) {
    let result = metadata_token_allowed(kind, expiry, token);
    let ghost exact_kind = kind@ == seq!['B', 'e', 'a', 'r', 'e', 'r'];
    proof {
        reveal_strlit("Bearer");
        assert("Bearer"@ =~= seq!['B', 'e', 'a', 'r', 'e', 'r']);
    }
    let ghost expected = exact_kind && 61 <= expiry < 86_401
        && 0 < token@.len() < 16_385
        && forall |i: int| 0 <= i < token@.len() ==>
            !((#[trigger] token@[i]) < 33 || token@[i] == 127);
    assert(result == expected); // checks metadata_token_rule with check_metadata_token in metadata_token_policy_preserves_size_lease_and_header_edges
    let minimum = metadata_token_allowed("Bearer", 61, &[b'x']);
    let expires_at_refresh = metadata_token_allowed("Bearer", 60, &[b'x']);
    let expires_too_late = metadata_token_allowed("Bearer", 86_401, &[b'x']);
    let control_byte = metadata_token_allowed("Bearer", 61, &[b'x', 127]);
    assert(minimum && !expires_at_refresh && !expires_too_late && !control_byte);
}

}
