use cma_core_store::conversation_pending_approvals::rules::*;
use vstd::prelude::*;

verus! {
    fn window(enabled: bool, verified_prefix: bool, segmented: bool, last: u64) {
        let exact = suffix(true, false, true, 201);
        assert(exact == Some(Suffix {after: 1, through: 201, bytes: 4194304})); // checks approval_suffix_rule with conversation_pending_approvals_client::window in conversation_pending_approvals::only_certified_long_history_uses_the_exact_suffix_budget
        let short = suffix(true, true, true, 200);
        assert(short.is_none());
        let untrusted = suffix(true, false, false, 201);
        assert(untrusted.is_none());
        if let Some(plan) = suffix(enabled, verified_prefix, segmented, last) {
            assert(enabled && (verified_prefix || segmented));
            assert(plan.through == last && plan.after as int + 200 == last as int);
            assert(plan.bytes == 4_194_304);
        }
    }

    fn fallback(pending: Option<u64>, last: u64) {
        let full = projection(None::<u64>, 301);
        assert(full == Projection::ReadPrefix(301)); // checks approval_fallback_rule with conversation_pending_approvals_client::fallback in conversation_pending_approvals::failed_suffix_reset_runs_the_full_snapshot_in_order
        let complete = projection(Some(7u64), 301);
        assert(complete == Projection::Complete(7u64));
        if let Projection::ReadPrefix(through) = projection(pending, last) {
            assert(through == last && pending.is_none());
        }
    }
}
