use cma_core_store::sandbox_transactions::operation_completion_rules::{
    authority_field, rollback_admission, status_copy, supported_operator, terminal_field, terminal_field_root_len,
    terminal_operator, terminal_plan, terminal_status, terminal_update, RollbackRefusal,
    StatusCopy, TerminalGuard, TerminalOperator, TerminalUpdateRefusal,
};
use cma_operation_runner::fenced_timeout::QuiescenceEvidence;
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
        assert(exact); // checks terminal_plan_rule with operation_completion_client::a_plan_follows_the_held_phase in operation_completion_rules::a_terminal_write_ends_only_the_held_phase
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
        assert(exact); // checks rollback_admission_rule with operation_completion_client::a_cancelled_pause_needs_its_runtime in operation_completion_rules::a_rollback_needs_its_own_proof_first
    }

    pub fn a_terminal_write_leaves_the_status(next: &str, in_flight: &str)
        requires next@ != in_flight@,
    {
        let left = terminal_status(Some(next), in_flight);
        let kept = terminal_status(Some(in_flight), in_flight);
        let unnamed = terminal_status(None, in_flight);
        assert(left is Some && left->0@ == next@ && kept is None && unnamed is None); // checks terminal_status_rule with operation_completion_client::a_terminal_write_leaves_the_status in operation_completion_rules::a_terminal_write_leaves_the_in_flight_status
    }

    pub fn a_record_carries_its_status(record: u64) {
        let inside = status_copy(Some(record));
        let path = status_copy::<u64>(None);
        assert(inside == StatusCopy::Inside(record) && path is Path); // checks status_copy_rule with operation_completion_client::a_record_carries_its_status in operation_completion_rules::a_replaced_record_keeps_its_status_inside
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
        assert(set && unset && increment && add && pull && !push); // checks supported_operator_rule with operation_completion_client::only_five_operators_are_supported in operation_completion_rules::a_terminal_update_keeps_the_authority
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
        assert(id && lease && result && phase && proof_field && cause && !status); // checks authority_field_rule with operation_completion_client::the_operation_owns_its_fields in operation_completion_rules::a_terminal_update_keeps_the_authority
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
        assert(exact); // checks terminal_operator_rule with operation_completion_client::a_shape_is_judged_first in operation_completion_rules::a_terminal_update_keeps_the_authority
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
        assert(refusal == Some(TerminalUpdateRefusal::Operator)); // checks terminal_update_rule with operation_completion_client::the_first_refusal_wins in operation_completion_rules::a_terminal_update_keeps_the_authority
    }

    fn the_first_dot_splits_the_field(field: &[u8], first: usize)
        requires
            first < field@.len(),
            field@[first as int] == b'.',
            forall |i: int| 0 <= i < first ==> #[trigger] field@[i] != b'.',
    {
        let end = terminal_field_root_len(field);
        assert(end == first); // checks terminal_field_root_rule with operation_completion_client::the_first_dot_splits_the_field in operation_completion_rules::the_exact_first_dot_delimits_authority
    }

    fn the_terminal_field_projects_the_original_typed_value(value: u64) {
        let accepted = terminal_field(Some(Some(value)));
        let malformed = terminal_field::<u64>(Some(None));
        let missing = terminal_field::<u64>(None);
        assert(accepted == Some(value) && malformed is None && missing is None); // checks terminal_field_projection_rule with operation_completion_client::the_terminal_field_projects_the_original_typed_value in operation_completion_rules::terminal_field_keeps_only_the_typed_value
    }
}
