use cma_runtime_wire::fenced::{reply_view, request_view};

verus! {

pub open spec fn removal_request_result(
    status: WorkspaceStatus, kind: MajorOpKind, allowed: bool,
) -> bool {
    allowed <==> (status, kind) == (WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace)
}

pub open spec fn offline_removal_result(
    status: SandboxStatus, parent_owner: &str, workspace_owner: &str, allowed: bool,
) -> bool {
    let online = !(status is Paused || status is Retired);
    !allowed <==> online || parent_owner@ != workspace_owner@
}

pub open spec fn removal_receipt_result<S>(
    request: &RequestIdentity<'_, RemoveWorkspacePayloadWithSlots<S>>,
    reply: &ReplyEvidence<'_, RemoveWorkspaceReceipt>,
    result: bool,
) -> bool {
    let (requested_fence, requested) = request_view(request);
    let (received_fence, received) = reply_view(reply);
    result == (received_fence == requested_fence
        && received.rt_op_id@ == requested.rt_op_id@
        && received.workspace_id@ == requested.workspace_id@)
}

pub open spec fn removal_finality_budget_result(phase: OpExecPhase, budget: Option<u64>) -> bool {
    &&& (budget is Some <==> phase is FencingRollback)
    &&& (budget matches Some(ms) ==> ms == 5_000)
}

pub open spec fn removal_publication_result<S, Error>(
    request: &RequestIdentity<'_, RemoveWorkspacePayloadWithSlots<S>>,
    observed: &Result<ReplyEvidence<'_, RemoveWorkspaceReceipt>, RemovalSendFailure<Error>>,
    result: &RemovalPublication<Error>,
) -> bool {
    &&& (*result is Publish <==> (*observed matches Ok(reply) && removal_receipt_result(request, &reply, true)))
    &&& (*result is TryOffline <==> *observed matches Err(RemovalSendFailure::Unavailable(_)))
    &&& (*result is Conflict <==> (*observed matches Err(RemovalSendFailure::StaleFence))
        || (*observed matches Ok(reply) && removal_receipt_result(request, &reply, false)))
    &&& (*result matches RemovalPublication::TryOffline(error) ==> *observed == Err(RemovalSendFailure::Unavailable(error)))
}

pub open spec fn child_scope_result(
    workspace: RemovalChildScope<'_>, child: RemovalChildScope<'_>, result: bool,
) -> bool {
    let same_scope = (workspace.workspace_id@, workspace.sandbox_id@, workspace.owner@)
        == (child.workspace_id@, child.sandbox_id@, child.owner@);
    result == same_scope
}

pub open spec fn settled_child_result(child: ChildDeleteState, result: bool) -> bool {
    let unsettled = !child.deleted || !child.work_settled
        || child.has_operation || child.has_requested_stop || child.has_active_turn;
    result == !unsettled
}

pub open spec fn victim_prefix(admitted: Seq<&str>, observed: Seq<&str>, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> #[trigger] admitted[i]@ == observed[i]@
}

pub open spec fn same_victim_ids(admitted: Seq<&str>, observed: Seq<&str>) -> bool {
    admitted.len() == observed.len() && victim_prefix(admitted, observed, admitted.len() as int)
}

pub open spec fn victim_ids_result(admitted: Seq<&str>, observed: Seq<&str>, result: bool) -> bool {
    result == same_victim_ids(admitted, observed)
}

pub open spec fn victim_set_result(admitted: RemovalVictims<'_>, observed: RemovalVictims<'_>, result: bool) -> bool {
    exists|agents_match: bool|
        #[trigger] victim_ids_result(admitted.agents@, observed.agents@, agents_match)
        && if agents_match {
            victim_ids_result(admitted.worktrees@, observed.worktrees@, result)
        } else {
            !result
        }
}

pub open spec fn removal_cascade_result(
    victims_match: bool, terminal: bool, fencing_rollback: bool, result: RemovalCascade,
) -> bool {
    &&& (result is Refuse <==> !victims_match)
    &&& (result is Terminal <==> victims_match && terminal)
    &&& (result is WaitForFinality <==> victims_match && !terminal && fencing_rollback)
    &&& (result is StageChildControls <==> victims_match && !terminal && !fencing_rollback)
}

}
