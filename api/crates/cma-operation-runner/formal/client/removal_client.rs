use cma_operation_runner::removal::*;
use cma_runtime_wire::wire::v4::{RemoveWorkspacePayloadWithSlots, RemoveWorkspaceReceipt};

verus! {

pub fn check_removal_receipt_identity(request: RemoveWorkspacePayloadWithSlots<()>, receipt: RemoveWorkspaceReceipt) {
    let request = FencedRequest::<_, (), ()> {
        authority_fence: 19, request, provenance: None, startup_access_tool: None,
    };
    let receipt = FencedReceipt::<_, ()> {
        authority_fence: 18, receipt, runtime_status: None,
    };
    let valid = removal_receipt_matches(request.request_identity(), receipt.reply_evidence());
    assert(!valid); // checks removal_receipt_result with check_removal_receipt_identity in removal_receipt::requires_the_exact_removal_receipt_identity
}

pub fn check_removal_child_scope(
    workspace: RemovalChildScope<'_>, child: RemovalChildScope<'_>,
)
    requires child.workspace_id@ == workspace.workspace_id@,
        child.sandbox_id@ == workspace.sandbox_id@,
        child.owner@ != workspace.owner@,
{
    let belongs = removal_child_belongs(workspace, child);
    assert(!belongs); // checks child_scope_result with check_removal_child_scope in removal_receipt::qualifies_the_exact_child_scope
}

pub fn check_settled_removal_child() {
    let child = ChildDeleteState {
        deleted: true, has_operation: false, has_requested_stop: false,
        has_active_turn: true, work_settled: true,
    };
    let settled = removal_child_is_settled(child);
    assert(!settled); // checks settled_child_result with check_settled_removal_child in removal_receipt::rejects_each_pending_child_obligation
}

pub fn check_victim_sequences(agent: &str, tree: &str) {
    let admitted = RemovalVictims { agents: &[agent], worktrees: &[tree] };
    let missing_tree = RemovalVictims { agents: &[agent], worktrees: &[] };
    let matches = removal_victims_match(admitted, missing_tree);
    assert(!matches); // checks victim_set_result with check_victim_sequences in removal_receipt::matches_exact_ordered_victim_sequences
}

pub fn check_victim_ids(id: &str, shifted: &str)
    requires id@ != shifted@,
{
    let admitted = RemovalVictims { agents: &[id], worktrees: &[] };
    let changed = RemovalVictims { agents: &[shifted], worktrees: &[] };
    let matches = removal_victims_match(admitted, changed);
    assert(!matches); // checks victim_ids_result with check_victim_ids in removal_receipt::matches_exact_ordered_victim_sequences
}

pub fn check_removal_cascade() {
    let changed = removal_cascade(false, true, true);
    assert(changed is Refuse); // checks removal_cascade_result with check_removal_cascade in removal_receipt::removal_cascade_preserves_refusal_and_rollback_order
    let terminal = removal_cascade(true, true, true);
    assert(terminal is Terminal);
    let waiting = removal_cascade(true, false, true);
    assert(waiting is WaitForFinality);
}

}
