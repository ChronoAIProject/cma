use cma_core_store::sandbox_transactions::lost_revive_rules::{
    command_receipt_named, lost_revive_child, lost_revive_recoverable, revive_rollback_dispatch,
    LostReviveLease,
};
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;

verus! {
    pub fn only_a_parked_rollback_of_a_lost_runtime_recovers() {
        let lost = LostReviveLease { phase: OpExecPhase::FencingRollback, runtime_lost: true };
        let recovers = lost_revive_recoverable(true, false, false, Some(lost));
        let running = lost_revive_recoverable(true, true, false, Some(lost));
        let busy = lost_revive_recoverable(true, false, true, Some(lost));
        let active = lost_revive_recoverable(false, false, false, Some(lost));
        let executing = lost_revive_recoverable(true, false, false, Some(LostReviveLease { phase: OpExecPhase::Executing, runtime_lost: true }));
        let other = lost_revive_recoverable(true, false, false, Some(LostReviveLease { phase: OpExecPhase::FencingRollback, runtime_lost: false }));
        let unleased = lost_revive_recoverable(true, false, false, None);
        assert(recovers && !running && !busy && !active && !executing && !other && !unleased); // checks lost_revive_recoverable_rule with lost_revive_client::only_a_parked_rollback_of_a_lost_runtime_recovers in lost_revive::only_a_parked_rollback_of_a_lost_runtime_recovers
    }

    pub fn only_the_current_dispatch_rolls_back() {
        let current = revive_rollback_dispatch(true, false, true, true);
        let settled = revive_rollback_dispatch(false, false, true, true);
        let running = revive_rollback_dispatch(true, true, true, true);
        let old = revive_rollback_dispatch(true, false, false, true);
        let ordinary = revive_rollback_dispatch(true, false, true, false);
        assert(current && !settled && !running && !old && !ordinary); // checks revive_rollback_dispatch_rule with lost_revive_client::only_the_current_dispatch_rolls_back in lost_revive::only_the_current_dispatch_rolls_back
    }

    pub fn a_child_of_this_revive_is_not_written_again() {
        let free = lost_revive_child(None);
        let current = lost_revive_child(Some(true));
        let abandoned = lost_revive_child(Some(false));
        assert(free is Install && current is Keep && abandoned is Replace); // checks lost_revive_child_rule with lost_revive_client::a_child_of_this_revive_is_not_written_again in lost_revive::a_child_of_this_revive_is_not_written_again
    }

    pub fn a_receipt_needs_its_exact_digest() {
        proof {
            reveal_strlit("d1");
            reveal_strlit("d2");
            assert("d1"@[1] != "d2"@[1]);
        }
        let exact = command_receipt_named(Some("d1"), "d1");
        let other = command_receipt_named(Some("d2"), "d1");
        let missing = command_receipt_named(None, "d1");
        assert(exact && !other && !missing); // checks command_receipt_named_rule with lost_revive_client::a_receipt_needs_its_exact_digest in lost_revive::a_receipt_needs_its_exact_digest
    }
}
