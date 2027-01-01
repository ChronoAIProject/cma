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
}
