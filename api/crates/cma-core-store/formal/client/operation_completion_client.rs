use cma_core_store::sandbox_transactions::operation_completion_rules::{
    authority_field, handoff_dispatch, handoff_fence, rollback_admission, status_copy,
    supported_operator, terminal_answer, terminal_operator, terminal_plan, terminal_replay,
    terminal_status, terminal_update, HandoffDispatch, RollbackRefusal, StatusCopy, TerminalAnswer,
    TerminalGuard, TerminalOperator, TerminalUpdateRefusal,
};
use cma_kit_mongo::guarded::TransitionOutcome;
use cma_operation_runner::fenced_timeout::{Confirmed, QuiescenceEvidence};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;

verus! {
    pub open spec fn unknown_operator(name: &str) -> bool {
        name@ != "$set"@ && name@ != "$unset"@ && name@ != "$inc"@ && name@ != "$addToSet"@ && name@ != "$pull"@
    }

    pub open spec fn plain_field(root: &str) -> bool {
        &&& root@ != "_id"@ && root@ != "op_lease"@ && root@ != "op_terminal_result"@
        &&& root@ != "op_committed_phase"@ && root@ != "op_rollback_proof"@ && root@ != "op_rollback_cause"@
    }

    pub fn a_plan_follows_the_held_phase(cause: u64) {
        let commit = terminal_plan::<u64>(OpExecPhase::Executing, None);
        let late_commit = terminal_plan::<u64>(OpExecPhase::FencingRollback, None);
        let rollback = terminal_plan(OpExecPhase::FencingRollback, Some(cause));
        let early_rollback = terminal_plan(OpExecPhase::Executing, Some(cause));
        let ghost exact = commit is Some && commit->0.phase is Executing && commit->0.guard is BeforeDeadline
            && late_commit is None && early_rollback is None && rollback is Some
            && rollback->0.phase is FencingRollback && rollback->0.guard == TerminalGuard::Recorded(cause);
        assert(exact); // checks terminal_plan_rule with operation_completion_client::a_plan_follows_the_held_phase in sandbox_operation_completion::a_terminal_write_ends_only_the_held_phase
    }

    pub fn a_cancelled_pause_needs_its_runtime(retained: &QuiescenceEvidence, gone: &QuiescenceEvidence)
        requires *retained is RetainedRuntime, !(*gone is RetainedRuntime),
    {
        proof { reveal_strlit("active"); reveal_strlit("paused"); }
        let foreign = rollback_admission(|| -> (proved: bool) ensures !proved { false }, MajorOpKind::PauseSandbox, Some("active"), gone);
        let cancelled = rollback_admission(|| -> (proved: bool) ensures proved { true }, MajorOpKind::PauseSandbox, Some("active"), gone);
        let alive = rollback_admission(|| -> (proved: bool) ensures proved { true }, MajorOpKind::PauseSandbox, Some("active"), retained);
        let paused = rollback_admission(|| -> (proved: bool) ensures proved { true }, MajorOpKind::PauseSandbox, Some("paused"), gone);
        let unnamed = rollback_admission(|| -> (proved: bool) ensures proved { true }, MajorOpKind::PauseSandbox, None, gone);
        let revive = rollback_admission(|| -> (proved: bool) ensures proved { true }, MajorOpKind::ReviveSandbox, Some("active"), gone);
        let ghost exact = foreign == Err::<(), _>(RollbackRefusal::ForeignProof) && cancelled == Err::<(), _>(RollbackRefusal::RuntimeNotRetained)
            && alive is Ok && paused is Ok && unnamed is Ok && revive is Ok;
        assert(exact); // checks rollback_admission_rule with operation_completion_client::a_cancelled_pause_needs_its_runtime in sandbox_operation_completion::a_rollback_needs_its_own_proof_first
    }

    pub fn a_terminal_write_leaves_the_status(next: &str, in_flight: &str)
        requires next@ != in_flight@,
    {
        let left = terminal_status(Some(next), in_flight);
        let kept = terminal_status(Some(in_flight), in_flight);
        let unnamed = terminal_status(None, in_flight);
        assert(left is Some && left->0@ == next@ && kept is None && unnamed is None); // checks terminal_status_rule with operation_completion_client::a_terminal_write_leaves_the_status in sandbox_operation_completion::a_terminal_write_leaves_the_in_flight_status
    }

    pub fn a_record_carries_its_status(record: u64) {
        let inside = status_copy(Some(record));
        let path = status_copy::<u64>(None);
        assert(inside == StatusCopy::Inside(record) && path is Path); // checks status_copy_rule with operation_completion_client::a_record_carries_its_status in sandbox_operation_completion::a_commit_records_its_status_phase_and_receipt
    }

    pub fn only_five_operators_are_supported() {
        proof { reveal_strlit("$set"); reveal_strlit("$unset"); reveal_strlit("$inc"); reveal_strlit("$addToSet"); reveal_strlit("$pull"); reveal_strlit("$push"); }
        let set = supported_operator("$set");
        let unset = supported_operator("$unset");
        let increment = supported_operator("$inc");
        let add = supported_operator("$addToSet");
        let pull = supported_operator("$pull");
        proof { assert("$push"@[2] != "$pull"@[2] || "$push"@[3] != "$pull"@[3]); }
        let push = supported_operator("$push");
        assert(set && unset && increment && add && pull && !push); // checks supported_operator_rule with operation_completion_client::only_five_operators_are_supported in sandbox_operation_completion::a_terminal_update_keeps_the_authority
    }

    pub fn the_operation_owns_its_fields() {
        proof { reveal_strlit("_id"); reveal_strlit("op_lease"); reveal_strlit("op_terminal_result"); reveal_strlit("op_committed_phase"); reveal_strlit("op_rollback_proof"); reveal_strlit("op_rollback_cause"); reveal_strlit("status"); }
        let id = authority_field("_id");
        let lease = authority_field("op_lease");
        let result = authority_field("op_terminal_result");
        let phase = authority_field("op_committed_phase");
        let proof_field = authority_field("op_rollback_proof");
        let cause = authority_field("op_rollback_cause");
        let status = authority_field("status");
        assert(id && lease && result && phase && proof_field && cause && !status); // checks authority_field_rule with operation_completion_client::the_operation_owns_its_fields in sandbox_operation_completion::a_terminal_update_keeps_the_authority
    }

    pub fn a_shape_is_judged_first(unknown: &str, root: &str)
        requires unknown_operator(unknown), plain_field(root),
    {
        proof { reveal_strlit("$set"); reveal_strlit("_id"); }
        let shape = terminal_operator(&TerminalOperator { name: unknown, roots: None });
        let owned: Vec<&str> = vec![root, "_id"];
        assert(owned@[1]@ == "_id"@);
        let named = terminal_operator(&TerminalOperator { name: "$set", roots: Some(owned) });
        let other: Vec<&str> = vec!["_id"];
        let operator = terminal_operator(&TerminalOperator { name: unknown, roots: Some(other) });
        let plain: Vec<&str> = vec![root];
        let free = terminal_operator(&TerminalOperator { name: "$set", roots: Some(plain) });
        let ghost exact = shape == Some(TerminalUpdateRefusal::Shape) && named == Some(TerminalUpdateRefusal::Authority)
            && operator == Some(TerminalUpdateRefusal::Operator) && free is None;
        assert(exact); // checks terminal_operator_rule with operation_completion_client::a_shape_is_judged_first in sandbox_operation_completion::a_terminal_update_keeps_the_authority
    }

    pub fn the_first_refusal_wins(unknown: &str, root: &str)
        requires unknown_operator(unknown), plain_field(root),
    {
        let plain: Vec<&str> = vec![root];
        let other: Vec<&str> = vec![root];
        let operators = [
            TerminalOperator { name: "$set", roots: Some(plain) },
            TerminalOperator { name: unknown, roots: Some(other) },
            TerminalOperator { name: "$set", roots: None },
        ];
        let refusal = terminal_update(&operators);
        assert(refusal == Some(TerminalUpdateRefusal::Operator)); // checks terminal_update_rule with operation_completion_client::the_first_refusal_wins in sandbox_operation_completion::a_terminal_update_keeps_the_authority
    }

    pub fn only_a_superseded_write_reads_its_receipt() {
        let applied = terminal_answer(TransitionOutcome::Applied);
        let stale = terminal_answer(TransitionOutcome::StaleFence);
        let superseded = terminal_answer(TransitionOutcome::Superseded);
        let ghost exact = applied == TerminalAnswer::Settled(Confirmed::Applied(()))
            && stale == TerminalAnswer::Settled(Confirmed::StaleFence) && superseded is ReadReceipt;
        assert(exact); // checks terminal_answer_rule with operation_completion_client::only_a_superseded_write_reads_its_receipt in sandbox_operation_completion::only_the_exact_receipt_is_a_replay
    }

    pub fn a_receipt_is_a_replay(receipt: u64) {
        let replayed = terminal_replay(Some(receipt));
        let superseded = terminal_replay::<u64>(None);
        assert(replayed == Confirmed::Replayed(()) && superseded is Superseded); // checks terminal_replay_rule with operation_completion_client::a_receipt_is_a_replay in sandbox_operation_completion::only_the_exact_receipt_is_a_replay
    }

    pub fn a_rolled_back_update_hands_over_its_anchor(recorded: u64) {
        let target = handoff_dispatch::<u64>(None, |_recorded: &u64| -> (proved: bool) ensures !proved { false });
        let anchor = handoff_dispatch(Some(recorded), |_recorded: &u64| -> (proved: bool) ensures proved { true });
        let foreign = handoff_dispatch(Some(recorded), |_recorded: &u64| -> (proved: bool) ensures !proved { false });
        let ghost exact = target == Some(HandoffDispatch::<u64>::Target) && anchor == Some(HandoffDispatch::Anchor(recorded)) && foreign is None;
        assert(exact); // checks handoff_dispatch_rule with operation_completion_client::a_rolled_back_update_hands_over_its_anchor in sandbox_operation_completion::a_rolled_back_update_needs_its_own_proof
    }

    pub fn a_pause_holds_the_next_fence() {
        let next = handoff_fence(7);
        let last = handoff_fence(u64::MAX);
        assert(next == Some(8u64) && last is None); // checks handoff_fence_rule with operation_completion_client::a_pause_holds_the_next_fence in sandbox_operation_completion::a_pause_receipt_names_the_next_fence
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::operation_completion_rules::*;

    /// The same inputs have one answer.
    proof fn rollback_admission_has_one_answer<Call0: FnOnce() -> bool>(
        proved: Call0, kind: MajorOpKind, status: Option<&str>, evidence: &QuiescenceEvidence, one: Result<(), RollbackRefusal>, other: Result<(), RollbackRefusal>,
    )
        requires
            cma_core_store::rules::answers_one_result(proved),
            rollback_admission_rule(proved, kind, status, evidence, one),
            rollback_admission_rule(proved, kind, status, evidence, other),
        ensures
            one == other,
    {
        if one is Ok && other is Ok {
            assert(one->Ok_0 == other->Ok_0);
        }
    }

    /// The same inputs have one answer.
    proof fn handoff_dispatch_has_one_answer<R, Call1: FnOnce(&R) -> bool>(
        rollback: Option<R>, proved: Call1, one: Option<HandoffDispatch<R>>, other: Option<HandoffDispatch<R>>,
    )
        requires
            handoff_answers(rollback, proved),
            handoff_dispatch_rule(rollback, proved, one),
            handoff_dispatch_rule(rollback, proved, other),
        ensures
            one == other,
    {
    }
}
