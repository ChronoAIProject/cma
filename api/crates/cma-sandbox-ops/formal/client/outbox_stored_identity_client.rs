use cma_sandbox_ops::outbox_stored_identity_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_stored_debt_key_matches_rule(expected: &str) {
    let equal = stored_debt_key_matches(expected, expected);
    assert(equal); // checks stored_debt_key_matches_rule with outbox_stored_identity_client::check_stored_debt_key_matches_rule in outbox_stored_identity::stored_identity_matches_full_keys_and_exact_shard
    proof! {
        reveal_strlit("key-a");
        reveal_strlit("key-ab");
    }
    let extended = stored_debt_key_matches("key-ab", "key-a");
    assert(!extended);
}

pub fn check_stored_debt_shard_matches_rule() {
    let equal = stored_debt_shard_matches(412, 412);
    assert(equal); // checks stored_debt_shard_matches_rule with outbox_stored_identity_client::check_stored_debt_shard_matches_rule in outbox_stored_identity::stored_identity_matches_full_keys_and_exact_shard
    let left = stored_debt_shard_matches(411, 412);
    assert(!left);
    let right = stored_debt_shard_matches(413, 412);
    assert(!right);
}

}
