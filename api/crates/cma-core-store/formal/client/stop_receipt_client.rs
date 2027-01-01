use cma_core_store::sandbox_transactions::stop_receipt_rules::*;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {
    fn receipt() {
        proof { reveal_strlit("boot-a"); reveal_strlit("home-a"); reveal_strlit(""); }
        let stop = StopOperation { kind: MajorOpKind::StopAgent, phase: OpExecPhase::Executing };
        let fencing = StopOperation { kind: MajorOpKind::StopAgent, phase: OpExecPhase::FencingRollback };
        let restart = StopOperation { kind: MajorOpKind::RestartAgent, phase: OpExecPhase::Executing };
        let runtime = StoppedRuntime { generation: 7, boot: "boot-a", home: "home-a" };
        let homeless = StoppedRuntime { generation: 7, boot: "boot-a", home: "" };
        let yes = || -> (found: bool) ensures found { true };
        let no = || -> (found: bool) ensures !found { false };
        let timed = || -> (at: Option<u64>) ensures at == Some(9u64) { Some(9) };
        let untimed = || -> (at: Option<u64>) ensures at is None { None };
        let kept = stop_receipt_kept(stop, runtime, yes, timed);
        let waiting = stop_receipt_kept(fencing, runtime, yes, timed);
        let other = stop_receipt_kept(restart, runtime, yes, timed);
        let partial = stop_receipt_kept(stop, homeless, yes, timed);
        let foreign = stop_receipt_kept(stop, runtime, no, timed);
        let late = stop_receipt_kept(stop, runtime, yes, untimed);
        assert(kept && !waiting && !other && !partial && !foreign && !late); // checks stop_receipt_kept_rule with stop_receipt_client::receipt in stop_receipt::a_stop_receipt_needs_its_operation_its_runtime_and_its_time
    }

    fn answer() {
        let yes = || -> (found: bool) ensures found { true };
        let no = || -> (found: bool) ensures !found { false };
        let timed = || -> (at: Option<u64>) ensures at == Some(9u64) { Some(9) };
        let untimed = || -> (at: Option<u64>) ensures at is None { None };
        let answered = stop_answered(yes, timed);
        let foreign = stop_answered(no, timed);
        let late = stop_answered(yes, untimed);
        assert(answered && !foreign && !late); // checks stop_answered_rule with stop_receipt_client::answer in stop_receipt::a_stop_is_settled_only_for_its_reply_at_a_readable_time
    }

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
}
