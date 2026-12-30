use cma_core_store::queued_cancellation_apply::rules::*;
use vstd::prelude::*;

verus! {
    fn observation(current: bool, retained: bool, active: bool, seen: u64, live: u64) {
        let prior = withdrawal_observation(false, true, true, 8, 9);
        assert(prior == WithdrawalObservation::CheckPrior(8)); // checks withdrawal_observation_rule with queued_cancellation_apply_client::observation in queued_cancellation_apply::only_retained_active_turn_rechecks_the_previous_revision
        let stale = withdrawal_observation(false, false, true, 8, 9);
        assert(stale == WithdrawalObservation::Stale);
        let exact = withdrawal_observation(true, false, false, u64::MAX, 0);
        assert(exact == WithdrawalObservation::Current);
        if let WithdrawalObservation::CheckPrior(revision) = withdrawal_observation(current, retained, active, seen, live) {
            assert(!current && retained && active && revision == seen && seen as int + 1 == live as int);
        }
    }

    fn bounds(order: u64, revision: u64) {
        let exact = revive_receipt_bounds(19, 8);
        assert(exact == Some((19i64, 7i64))); // checks revive_receipt_bounds_rule with queued_cancellation_apply_client::bounds in queued_cancellation_apply::revive_receipt_filter_preserves_signed_source_coordinates
        let missing_prior = revive_receipt_bounds(19, 0);
        assert(missing_prior.is_none());
        if let Some((source, prior)) = revive_receipt_bounds(order, revision) {
            assert(source as int == order as int && prior >= 0 && prior as int + 1 == revision as int);
        }
    }

    fn stale_writes() {
        let plan = stale_source_writes();
        assert(plan.0 == StaleSourceWrite::Source && plan.1 == StaleSourceWrite::Resources); // checks stale_source_writes_rule with queued_cancellation_apply_client::stale_writes in queued_cancellation_apply::source_confirmation_precedes_resource_fences
    }
}
