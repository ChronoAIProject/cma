use cma_core_store::create_rollback::rules::compact_home_receipt_matches;
use vstd::prelude::*;

verus! {
    pub fn compact_home_receipts_require_exact_volume(compact: &str, attachment: &str) {
        let same = compact_home_receipt_matches("vol-1", "vol-1");
        let different = compact_home_receipt_matches("vol-1", "vol-2");
        assert(same && !different); // checks compact_home_receipt_rule with create_rollback_client::compact_home_receipts_require_exact_volume in create_rollback::detached_home_authority_serializes_identical_home_receipt_compactly_and_round_trips

        let matches = compact_home_receipt_matches(compact, attachment);
        assert(matches <==> compact@ == attachment@);
    }
}
