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

pub open spec fn removal_parent_action_result(
    status: SandboxStatus, parent_owner: &str, workspace_owner: &str,
    capturing_checkpoint: bool, archive_verified: Option<bool>, result: RemovalParentAction,
) -> bool {
    let refusal = archive_verified == Some(false) || status is Retired;
    let pause_retry = parent_owner@ == workspace_owner@ && !capturing_checkpoint;
    &&& (result is Conflict <==> refusal)
    &&& (result is RetryPaused <==> !refusal && status is Paused && pause_retry)
    &&& (result is RetryPausing <==> !refusal && status is Pausing && pause_retry)
    &&& (result is AdvanceChildren <==> !refusal && status is Active)
    &&& (result is WaitForChildren <==> !refusal && !(status is Active)
        && !(pause_retry && (status is Paused || status is Pausing)))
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

pub open spec fn same_byte_prefix(left: Seq<u8>, right: Seq<u8>, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> #[trigger] left[i] == right[i]
}

pub open spec fn removal_bytes_before(left: Seq<u8>, right: Seq<u8>) -> bool {
    (left.len() < right.len() && same_byte_prefix(left, right, left.len() as int))
        || exists|i: int| 0 <= i < left.len() && i < right.len()
            && #[trigger] left[i] < right[i] && same_byte_prefix(left, right, i)
}

pub open spec fn checked_removal_prefix(
    workspace: RemovalChildScope<'_>, children: Seq<RemovalChild<'_>>, order: Seq<usize>, end: int,
) -> bool {
    &&& forall|p: int| 0 <= p < end ==> (#[trigger] order[p]) < children.len()
        && child_scope_result(workspace, children[order[p] as int].scope, true)
    &&& forall|p: int, q: int| #![trigger order[p], order[q]]
        0 <= p < q < end ==> order[p] != order[q]
    &&& forall|p: int| 0 < p < end ==> removal_bytes_before(
        vstd::utf8::encode_utf8(children[order[p - 1] as int].id@),
        vstd::utf8::encode_utf8((#[trigger] children[order[p] as int]).id@))
}

pub open spec fn slots_match_order(
    children: Seq<RemovalChild<'_>>, order: Seq<usize>, slots: Seq<&str>, end: int,
) -> bool {
    &&& slots.len() == end
    &&& forall|p: int| 0 <= p < end ==> #[trigger] slots[p] == children[order[p] as int].id
}

pub open spec fn removal_seen(used: Seq<bool>, order: Seq<usize>, end: int, size: int) -> bool {
    &&& used.len() == size
    &&& forall|id: int| 0 <= id < size ==> (#[trigger] used[id] <==>
        exists|p: int| 0 <= p < end && (#[trigger] order[p]) as int == id)
}

pub open spec fn removal_child_slots_result(
    workspace: RemovalChildScope<'_>, children: Seq<RemovalChild<'_>>, order: Seq<usize>,
    result: &Option<Vec<&str>>,
) -> bool {
    &&& (*result is Some <==> children.len() == order.len()
        && checked_removal_prefix(workspace, children, order, order.len() as int))
    &&& (*result is Some ==> forall|index: usize| index < children.len() ==> #[trigger] order.contains(index))
    &&& (*result matches Some(slots) ==> slots_match_order(children, order, slots@, order.len() as int))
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
