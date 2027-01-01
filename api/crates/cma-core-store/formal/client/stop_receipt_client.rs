use cma_core_store::sandbox_transactions::stop_receipt_rules::*;
use vstd::prelude::*;

verus! {
    fn parents() {
        let current = StopParentRevisions { sandbox: 3, workspace: 5, worktree: 8 };
        let workspace = StopParentRevisions { sandbox: 3, workspace: 6, worktree: 8 };
        let swapped = StopParentRevisions { sandbox: 5, workspace: 3, worktree: 8 };
        let yes = || -> (same: bool) ensures same { true };
        let no = || -> (same: bool) ensures !same { false };
        let kept = stop_parents_kept(true, current, current, yes);
        let another = stop_parents_kept(false, current, current, yes);
        let moved = stop_parents_kept(true, current, workspace, yes);
        let mixed = stop_parents_kept(true, current, swapped, yes);
        let replaced = stop_parents_kept(true, current, current, no);
        assert(kept && !another && !moved && !mixed && !replaced); // checks stop_parents_kept_rule with stop_receipt_client::parents in stop_receipt::a_stop_keeps_its_agent_its_parents_and_its_runtime
    }

    /// The same inputs have one answer.
    proof fn stop_parents_kept_has_one_answer<F: FnOnce() -> bool>(
        same_agent: bool, current: StopParentRevisions, observed: StopParentRevisions, runtime: F, one: bool, other: bool,
    )
        requires
            runtime.requires(()), single_stop_answer(runtime),
            stop_parents_kept_rule(same_agent, current, observed, runtime, one),
            stop_parents_kept_rule(same_agent, current, observed, runtime, other),
        ensures
            one == other,
    {
    }
}
