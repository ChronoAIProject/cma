use cma_core_store::retained_provider_readback::revive_readback_rules::{
    reopen_deletions, retained_read_guard, revive_generation_pinned, revive_slot_ready,
    ReopenDeletions, RetainedReadGuard,
};
use cma_sandbox_domain::{status::WorktreeStatus, OpExecPhase};
use vstd::prelude::*;

verus! {
    pub fn only_the_named_operation_is_read(is_sandbox: bool, same_kind: bool) {
        let executing = retained_read_guard(is_sandbox, same_kind, OpExecPhase::Executing);
        let rollback = retained_read_guard(true, true, OpExecPhase::FencingRollback);
        let live = retained_read_guard(true, true, OpExecPhase::Executing);
        assert((is_sandbox && same_kind || executing is Refused) && rollback is PhaseOnly && live is BeforeDeadline); // checks retained_read_guard_rule with retained_revive_readback_client::only_the_named_operation_is_read in retained_revive_readback::another_operation_is_refused_before_any_read
    }

    pub fn a_changed_generation_is_not_reopened(admitted: u64)
        requires admitted < u64::MAX
    {
        let exact = revive_generation_pinned(admitted, admitted);
        let advanced = revive_generation_pinned(admitted + 1, admitted);
        assert(exact && !advanced); // checks revive_generation_pinned_rule with retained_revive_readback_client::a_changed_generation_is_not_reopened in retained_revive_readback::a_reopened_batch_keeps_its_generation_deletions_and_worktrees
    }

    pub fn a_dispatched_batch_keeps_its_deletions(batch: u64) {
        let dispatched = reopen_deletions(Some(batch));
        let first = reopen_deletions(None::<u64>);
        assert((dispatched matches ReopenDeletions::Dispatched(kept) && kept == batch) && first is Pending); // checks reopen_deletions_rule with retained_revive_readback_client::a_dispatched_batch_keeps_its_deletions in retained_revive_readback::a_reopened_batch_keeps_its_generation_deletions_and_worktrees
    }

    pub fn an_agent_needs_its_own_ready_worktree() {
        proof { reveal_strlit("agent-a"); reveal_strlit("agent-b"); }
        let own = revive_slot_ready(WorktreeStatus::Ready, Some("agent-a"), "agent-a");
        let other = revive_slot_ready(WorktreeStatus::Ready, Some("agent-b"), "agent-a");
        let unowned = revive_slot_ready(WorktreeStatus::Ready, None, "agent-a");
        let removing = revive_slot_ready(WorktreeStatus::Removing, Some("agent-a"), "agent-a");
        assert("agent-a"@[6] != "agent-b"@[6]);
        assert(own && !other && !unowned && !removing); // checks revive_slot_ready_rule with retained_revive_readback_client::an_agent_needs_its_own_ready_worktree in retained_revive_readback::a_reopened_batch_keeps_its_generation_deletions_and_worktrees
    }
}
