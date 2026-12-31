use cma_core_store::child_writer_claim_diagnostics::rules::*;
use vstd::prelude::*;

verus! {
    pub fn claim_history_cannot_recover_after_other_contention() {
        let keep = remains_parent_write_conflict(true, "parent_fence", Some(112));
        let other_phase = remains_parent_write_conflict(true, "child_write", Some(112));
        let other_code = remains_parent_write_conflict(true, "parent_fence", Some(11000));
        let already_lost = remains_parent_write_conflict(false, "parent_fence", Some(112));
        assert(keep && !other_phase && !other_code && !already_lost); // checks parent_contention_rule as child-writer-diagnostics-history with child_writer_claim_diagnostics_client::claim_history_cannot_recover_after_other_contention in child_writer_claim_diagnostics::claim_contention_and_duration_preserve_existing_bounds
    }

    pub fn elapsed_uses_the_original_unsigned_width() {
        let normal = claim_elapsed_millis(2);
        let overflow = claim_elapsed_millis(u64::MAX as u128 + 3);
        assert(normal == 2 && overflow == 2); // checks claim_elapsed_rule as child-writer-diagnostics-elapsed with child_writer_claim_diagnostics_client::elapsed_uses_the_original_unsigned_width in child_writer_claim_diagnostics::claim_contention_and_duration_preserve_existing_bounds
    }
}
