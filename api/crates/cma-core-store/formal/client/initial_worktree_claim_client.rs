use cma_core_store::initial_worktree_claim::rules::*;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {
    pub fn first_start_requires_the_original_fence() {
        let initial = initial_claim_lease_matches(
            AgentStatus::Starting,
            Some(InitialLease { kind: MajorOpKind::StartAgent, phase: OpExecPhase::Executing, fence: 1, origin: 1 }),
            1,
        );
        let successor = initial_claim_lease_matches(
            AgentStatus::Starting,
            Some(InitialLease { kind: MajorOpKind::StartAgent, phase: OpExecPhase::Executing, fence: 2, origin: 1 }),
            2,
        );
        assert(initial && !successor); // checks initial_claim_lease_rule as initial-worktree-claim-lease with initial_worktree_claim_client::first_start_requires_the_original_fence in initial_worktree_claim::initial_claim_requires_pristine_authority
    }

    pub fn the_claim_requires_no_queued_work() {
        let initial = InitialWork {
            attempts: 0, cleanup_not_before: false, cleanup_debt: 0, receipts: 0,
            original_open: false, resolved_skills: false, warm_conversation: false, live_skills: 0,
            pre_restart_command: false, worktree_recoveries: 0, requested_stop: false,
            failed: false, ready: false, conversation: false, runtime_generation: false,
            conversation_operation: false, active_turn: false, turn_timeout: false, queued_messages: 0,
        };
        let empty = initial_claim_work_is_empty(initial);
        let queued = initial_claim_work_is_empty(InitialWork { queued_messages: 1, ..initial });
        assert(empty && !queued); // checks initial_claim_state_rule as initial-worktree-claim-state with initial_worktree_claim_client::the_claim_requires_no_queued_work in initial_worktree_claim::initial_claim_requires_pristine_authority
    }

    pub fn prior_evidence_requires_explicit_fields() {
        let exact = initial_claim_history_matches(Some(1), true, Some(0), Some(0));
        let missing_null = initial_claim_history_matches(Some(1), false, Some(0), Some(0));
        let missing_journal = initial_claim_history_matches(Some(1), true, None, Some(0));
        assert(exact && !missing_null && !missing_journal); // checks initial_claim_history_rule as initial-worktree-claim-history with initial_worktree_claim_client::prior_evidence_requires_explicit_fields in initial_worktree_claim::initial_claim_requires_pristine_authority
    }

    pub fn unused_claim_needs_its_lease_and_empty_work(work: InitialWork) {
        let lease = InitialLease { kind: MajorOpKind::StartAgent, phase: OpExecPhase::Executing, fence: 1, origin: 1 };
        let empty = initial_claim_work_is_empty(work);
        let unused = initial_claim_unused(AgentStatus::Starting, Some(lease), 1, work);
        let missing = initial_claim_unused(AgentStatus::Starting, None, 1, work);
        assert(unused == empty && !missing); // checks initial_claim_unused_rule with initial_worktree_claim_client::unused_claim_needs_its_lease_and_empty_work in initial_worktree_claim::initial_claim_needs_its_lease_its_empty_work_and_the_stored_row
    }

    fn confirmed(row: u8) -> (answer: bool)
        ensures answer == (row == 1)
    { row == 1 }

    pub fn a_revision_needs_both_claims() {
        let both = initial_claim_qualifies(Some(1u8), || -> (r: bool) ensures r { true }, confirmed);
        let stored = initial_claim_qualifies(Some(2u8), || -> (r: bool) ensures r { true }, confirmed);
        let used = initial_claim_qualifies(Some(1u8), || -> (r: bool) ensures !r { false }, confirmed);
        let absent = initial_claim_qualifies(None, || -> (r: bool) ensures r { true }, confirmed);
        assert(both && !stored && !used && !absent); // checks initial_claim_qualifies_rule with initial_worktree_claim_client::a_revision_needs_both_claims in initial_worktree_claim::a_revision_asks_its_two_claims_only_behind_a_previous_row
    }

    fn a_vague_claim_is_no_answer() {
        let unused = || -> (r: bool) ensures r || !r { true };
        assert(!initial_claim_answers(Some(1u8), unused, confirmed));
        let unread = initial_claim_qualifies(None, unused, confirmed);
        assert(!unread);
        let retained = |row: u8| -> (r: bool) ensures r || !r { true };
        let free = || -> (r: bool) ensures r { true };
        let used = || -> (r: bool) ensures !r { false };
        assert(!initial_claim_answers(Some(1u8), free, retained) && initial_claim_answers(Some(1u8), used, retained));
    }

    /// The same claims have one answer.
    proof fn a_revision_has_one_answer<P, U: FnOnce() -> bool, R: FnOnce(P) -> bool>(
        previous: Option<P>, unused: U, retained: R, one: bool, other: bool,
    )
        requires
            initial_claim_answers(previous, unused, retained),
            initial_claim_qualifies_rule(previous, unused, retained, one),
            initial_claim_qualifies_rule(previous, unused, retained, other),
        ensures
            one == other,
    {
    }
}
