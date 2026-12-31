use cma_operation_runner::removal::*;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus},
};
use cma_runtime_wire::wire::v4::{RemoveWorkspacePayloadWithSlots, RemoveWorkspaceReceipt};

verus! {

pub fn check_removal_request(status: WorkspaceStatus, kind: MajorOpKind) {
    let allowed = removal_request_allowed(status, kind);
    assert(allowed <==> status is Removing && kind is RemoveWorkspace); // checks removal_request_result with check_removal_request in removal_receipt::removal_request_requires_removing_and_the_removal_lease
    let removing = removal_request_allowed(WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace);
    assert(removing);
    let creating = removal_request_allowed(WorkspaceStatus::Removing, MajorOpKind::CreateWorkspace);
    assert(!creating);
}

pub fn check_offline_removal(status: SandboxStatus, parent: &str, workspace: &str) {
    let allowed = offline_removal_allowed(status, parent, workspace);
    assert(allowed <==> (status is Paused || status is Retired) && parent@ == workspace@); // checks offline_removal_result with check_offline_removal in removal_receipt::offline_removal_requires_a_paused_or_retired_parent_and_matching_owner
    let retired = offline_removal_allowed(SandboxStatus::Retired, parent, parent);
    assert(retired);
    let active = offline_removal_allowed(SandboxStatus::Active, parent, parent);
    assert(!active);
}

pub fn check_removal_parent_action(
    status: SandboxStatus, parent: &str, workspace: &str, checkpoint: bool, archive: Option<bool>,
) {
    let action = removal_parent_action(status, parent, workspace, checkpoint, archive);
    assert(action is RetryPaused <==> status is Paused && parent@ == workspace@
        && !checkpoint && archive != Some(false));
    assert(action is RetryPausing <==> status is Pausing && parent@ == workspace@ && !checkpoint && archive != Some(false)); // checks removal_parent_action_result with check_removal_parent_action in removal_receipt::parent_routing_preserves_wait_and_conflict
    let pending = removal_parent_action(SandboxStatus::Active, parent, parent, false, Some(false));
    assert(pending is Conflict);
    let retired = removal_parent_action(SandboxStatus::Retired, parent, parent, false, Some(true));
    assert(retired is Conflict);
    let active = removal_parent_action(SandboxStatus::Active, parent, parent, false, None);
    assert(active is AdvanceChildren);
}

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

pub fn check_removal_finality_budget(phase: OpExecPhase) {
    let budget = removal_finality_budget_ms(phase);
    assert(phase is FencingRollback ==> budget == Some(5_000)); // checks removal_finality_budget_result with check_removal_finality_budget in removal_receipt::removal_finality_probe_is_reserved_for_rollback
    let executing = removal_finality_budget_ms(OpExecPhase::Executing);
    assert(executing == None);
}

pub fn check_removal_publication(
    request: FencedRequest<RemoveWorkspacePayloadWithSlots<()>, (), ()>,
    receipt: FencedReceipt<RemoveWorkspaceReceipt, ()>,
    error: u64,
) {
    let offline = classify_removal_reply(request.request_identity(), Err(RemovalSendFailure::Unavailable(error)));
    assert(offline == RemovalPublication::TryOffline(error)); // checks removal_publication_result with check_removal_publication in removal_receipt::removal_reply_selects_only_matching_publication_or_the_exact_offline_error
    let stale = classify_removal_reply::<_, u64>(request.request_identity(), Err(RemovalSendFailure::StaleFence));
    assert(stale is Conflict);
    let decision = classify_removal_reply::<_, u64>(request.request_identity(), Ok(receipt.reply_evidence()));
    assert(decision is Publish <==> receipt.authority_fence == request.authority_fence
        && receipt.receipt.rt_op_id@ == request.request.rt_op_id@
        && receipt.receipt.workspace_id@ == request.request.workspace_id@);
}

pub fn check_removal_child_slots<'a>(
    workspace: RemovalChildScope<'a>, children: &[RemovalChild<'a>], order: &[usize], id: &'a str,
) {
    let slots = removal_child_slots(workspace, children, order);
    assert(slots matches Some(ids) ==> forall|p: int| 0 <= p < order.len() ==> (#[trigger] ids@[p]) == children@[order@[p] as int].id); // checks removal_child_slots_result with check_removal_child_slots in removal_receipt::child_inventory_returns_every_exact_slot_once
    assert(slots is Some ==> forall|index: usize| index < children.len() ==> #[trigger] order@.contains(index));
    assert(children.len() != order.len() ==> slots is None);

    let child = RemovalChild { id, scope: workspace };
    let single = removal_child_slots(workspace, &[child], &[0]);
    assert(single is Some);
    let repeated = removal_child_slots(workspace, &[child, child], &[0, 0]);
    assert(repeated is None);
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
