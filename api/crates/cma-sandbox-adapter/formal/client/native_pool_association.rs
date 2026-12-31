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
    let exact = matches_digest_prefix(b"a", b"a");
    let longer = matches_digest_prefix(b"a0", b"a");
    assert(exact && !longer); // checks association_digest_rule with native_pool_association::pool_association_digest_examples in pool_association_uses_original_metadata
}

pub fn pool_association_name_examples() {
    let name: &[u8] = &[b'p', b'-'];
    let foreign: &[u8] = &[b'p', b'_'];
    let pool: &[u8] = &[b'p'];
    let prefix: &[u8] = &[];
    let member = matches_scoped_name(name, pool, prefix);
    let wrong = matches_scoped_name(foreign, pool, prefix);
    proof {
        assert(name@ =~= seq![b'p', b'-']);
        assert(foreign@ =~= seq![b'p', b'_']);
        assert(pool@ =~= seq![b'p']);
        assert(prefix@ =~= Seq::<u8>::empty());
        assert forall |i: int| 0 <= i < pool.len() implies
            #[trigger] name@[prefix.len() as int + i] == pool@[i] by {
            assert(i == 0);
        }
    }
    assert(member && !wrong); // checks association_name_rule with native_pool_association::pool_association_name_examples in pool_association_uses_original_metadata
}

}
