use cma_sandbox_adapter::pool_association::{
    matches_digest_prefix, matches_identity, matches_scoped_name,
};
use vstd::prelude::*;

verus! {

pub fn pool_association_identity_examples() {
    let name = matches_identity(Some("pool-1"), "hash", "pool-1");
    let missing = matches_identity(None, "", "");
    assert(name && !missing); // checks association_identity_rule with native_pool_association::pool_association_identity_examples in pool_association_uses_original_metadata
    let other = matches_identity(Some("pool-10"), "hash", "pool-1");
    assert(!other);
}

pub fn pool_association_digest_examples() {
    let exact = matches_digest_prefix(b"abc", "abc");
    let longer = matches_digest_prefix(b"abc0", "abc");
    assert(exact && !longer); // checks association_digest_rule with native_pool_association::pool_association_digest_examples in pool_association_uses_original_metadata
}

pub fn pool_association_name_examples() {
    let member = matches_scoped_name(b"home-pool-1-pod", b"pool-1", b"home-");
    let wrong = matches_scoped_name(b"home-pool-10-pod", b"pool-1", b"home-");
    assert(member && !wrong); // checks association_name_rule with native_pool_association::pool_association_name_examples in pool_association_uses_original_metadata
}

}
