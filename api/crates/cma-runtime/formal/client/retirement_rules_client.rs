use cma_runtime::retirement_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_version() {
        let old = transfer_version_allowed(Version::Legacy);
        assert(old); // checks transfer_version_rule as transfer-version with retirement_rules_client::check_version in retirement_rules::archive_transfer_contract
        let indexed = transfer_version_allowed(Version::Indexed);
        let collection = transfer_version_allowed(Version::Collection);
        let bounded = transfer_version_allowed(Version::Bounded);
        assert(indexed && !collection && !bounded);
    }

    pub fn check_proof(records: u32) {
        let good = &[b'a'; 64];
        assert forall|i: int| 0 <= i < 64 implies #[trigger] good@[i] == b'a' by {}
        let allowed = valid_transfer_proof(good, good, good, records);
        assert(allowed <==> 1 <= records <= 65_536); // checks transfer_proof_rule as transfer-proof with retirement_rules_client::check_proof in retirement_rules::archive_transfer_contract
        let last = valid_transfer_proof(good, good, good, 65_536);
        assert(last);
        let malformed = valid_transfer_proof(good, b"a", good, 1);
        assert(!malformed);
    }
}
