use cma_core_store::transaction_terminal::publication_rules::{
    abort_confirmed, abort_route, barrier_cleanup, commit_admission, commit_notifies_observer, fence_cleanup, first_read,
    precommit_refusal, BarrierCleanup, CommitAdmission, FenceCleanup, FirstRead,
};
use cma_kit_mongo::transactions::CommitFailure;
use vstd::prelude::*;

verus! {
    pub fn check_abort_route() {
        let unused = abort_route(false, false, false);
        let barrier = abort_route(true, false, false);
        let fence = abort_route(false, true, false);
        let stage = abort_route(false, false, true);
        assert(barrier is Acknowledge); // checks abort_route_result as abort-route-barrier with transaction_publication_client::check_abort_route in transaction_publication::only_a_used_transaction_sends_an_abort definition of transaction_terminal::publication_rules::abort_route
        assert(fence is Acknowledge); // checks abort_route_result as abort-route-fence with transaction_publication_client::check_abort_route in transaction_publication::only_a_used_transaction_sends_an_abort definition of transaction_terminal::publication_rules::abort_route
        assert(unused is Local && stage is Acknowledge); // checks abort_route_result as abort-route-stage with transaction_publication_client::check_abort_route in transaction_publication::only_a_used_transaction_sends_an_abort
    }

    pub fn a_scoped_start_reads_before_its_fence() {
        let scoped = first_read(true);
        let ordinary = first_read(false);
        assert(scoped is Barrier && ordinary is Caller); // checks first_read_rule with transaction_publication_client::a_scoped_start_reads_before_its_fence in transaction_publication::only_a_scoped_start_sends_the_barrier_read
    }

    pub fn a_reached_server_is_always_aborted() {
        let unreached = barrier_cleanup(true);
        let reached = barrier_cleanup(false);
        assert(unreached is NothingSent && reached is Abort); // checks barrier_cleanup_rule with transaction_publication_client::a_reached_server_is_always_aborted in transaction_publication::an_unreached_server_refuses_before_the_fence
    }

    pub fn only_a_requested_conflict_is_confirmed(requested: bool, write_conflict: bool) {
        let cleanup = fence_cleanup(requested, write_conflict);
        let confirmed = fence_cleanup(true, true);
        assert((cleanup is ConfirmAbort ==> requested && write_conflict) && confirmed is ConfirmAbort); // checks fence_cleanup_rule with transaction_publication_client::only_a_requested_conflict_is_confirmed in transaction_publication::fence_confirmation_needs_the_request_and_a_write_conflict
    }

    pub fn an_ended_authority_sends_no_commit(refusal: u64, error: u64) {
        let held = commit_admission(None::<u64>);
        let ended = commit_admission(Some(refusal));
        assert(held is Send && (ended matches CommitAdmission::AbortUnsent(kept) && kept == refusal)); // checks commit_admission_rule with transaction_publication_client::an_ended_authority_sends_no_commit in transaction_publication::a_refused_commit_keeps_custody_until_its_abort_is_known
        let released = precommit_refusal(refusal, Ok::<(), u64>(()));
        let retained = precommit_refusal(refusal, Err::<(), u64>(error));
        assert(released == Ok::<u64, u64>(refusal) && retained == Err::<u64, u64>(error)); // checks precommit_refusal_rule with transaction_publication_client::an_ended_authority_sends_no_commit in transaction_publication::a_refused_commit_keeps_custody_until_its_abort_is_known
    }

    pub fn an_uncertain_abort_is_not_confirmed() {
        let replied = abort_confirmed(true, false);
        let discarded = abort_confirmed(false, true);
        let uncertain = abort_confirmed(false, false);
        assert(replied && discarded && !uncertain); // checks abort_confirmed_rule with transaction_publication_client::an_uncertain_abort_is_not_confirmed in transaction_publication::an_unanswered_abort_is_not_confirmed
    }

    pub fn only_an_unknown_attempt_notifies_the_observer(result: &Result<(), CommitFailure<u64>>) {
        let notify = commit_notifies_observer(result);
        let committed = commit_notifies_observer(&Ok::<(), CommitFailure<u64>>(()));
        let unknown = commit_notifies_observer(&Err(CommitFailure::Unknown(7u64)));
        let transient = commit_notifies_observer(&Err(CommitFailure::Transient(7u64)));
        let refused = commit_notifies_observer(&Err(CommitFailure::Failed(7u64)));
        assert((notify <==> (result matches Err(failure) && failure is Unknown)) && unknown && !committed && !transient && !refused); // checks commit_notifies_observer_rule with transaction_publication_client::only_an_unknown_attempt_notifies_the_observer in transaction_publication::only_unknown_commit_attempts_notify_once
    }
}
