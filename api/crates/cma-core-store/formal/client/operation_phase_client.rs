use cma_core_store::sandbox_transactions::operation_phase_rules::{confirmed_transition, fence_refusal, missing_claim};
use cma_kit_mongo::guarded::{FenceCheck, TransitionOutcome};
use cma_operation_runner::fenced_timeout::Confirmed;
use vstd::prelude::*;

verus! {
    pub fn a_refused_write_keeps_its_reason() {
        let applied = confirmed_transition(TransitionOutcome::Applied);
        let stale = confirmed_transition(TransitionOutcome::StaleFence);
        let superseded = confirmed_transition(TransitionOutcome::Superseded);
        assert(applied is Applied && stale is StaleFence && superseded is Superseded); // checks confirmed_transition_rule with operation_phase_client::a_refused_write_keeps_its_reason in sandbox_claim_rules::a_refused_write_keeps_its_reason
    }

    pub fn only_the_current_fence_writes() {
        let current = fence_refusal::<u64>(FenceCheck::Current);
        let stale = fence_refusal::<u64>(FenceCheck::StaleFence);
        let superseded = fence_refusal::<u64>(FenceCheck::Superseded);
        assert(current is None && stale == Some(Confirmed::<u64>::StaleFence) && superseded == Some(Confirmed::<u64>::Superseded)); // checks fence_refusal_rule with operation_phase_client::only_the_current_fence_writes in sandbox_claim_rules::only_the_current_fence_writes
    }

    pub fn a_missing_row_confirms_no_claim() {
        let current = missing_claim::<u64>(FenceCheck::Current);
        let stale = missing_claim::<u64>(FenceCheck::StaleFence);
        assert(current is Superseded && stale is StaleFence); // checks missing_claim_rule with operation_phase_client::a_missing_row_confirms_no_claim in sandbox_claim_rules::a_missing_row_confirms_no_claim
    }
}
