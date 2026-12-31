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

pub proof fn removal_compare_at_difference(left: Seq<u8>, right: Seq<u8>, diff: int)
    requires
        0 <= diff < left.len(), diff < right.len(),
        same_byte_prefix(left, right, diff),
        left[diff] != right[diff],
    ensures removal_bytes_before(left, right) <==> left[diff] < right[diff],
{
    if left[diff] < right[diff] {
        assert(exists|i: int| 0 <= i < left.len() && i < right.len()
            && #[trigger] left[i] < right[i] && same_byte_prefix(left, right, i));
    } else {
        assert(!same_byte_prefix(left, right, left.len() as int));
        assert forall|i: int| 0 <= i < left.len() && i < right.len()
            && #[trigger] left[i] < right[i] implies !same_byte_prefix(left, right, i) by {
            if i < diff {
                assert(left[i] == right[i]);
            } else if i == diff {
                assert(left[i] >= right[i]);
            } else if same_byte_prefix(left, right, i) {
                assert(left[diff] == right[diff]);
            }
        }
    }
}


pub proof fn removal_compare_at_boundary(left: Seq<u8>, right: Seq<u8>, end: int)
    requires
        0 <= end <= left.len(), end <= right.len(),
        same_byte_prefix(left, right, end),
        end == left.len() || end == right.len() || left[end] != right[end],
    ensures removal_bytes_before(left, right)
        <==> end < right.len() && (end == left.len() || left[end] < right[end]),
{
    if end < left.len() && end < right.len() {
        removal_compare_at_difference(left, right, end);
    } else if right.len() == end {
        assert forall|i: int| 0 <= i < right.len() implies #[trigger] left[i] == right[i] by {};
    }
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

pub proof fn removal_seen_after_insert(
    before: Seq<bool>, after: Seq<bool>, order: Seq<usize>, end: int, size: int,
)
    requires
        0 <= end < order.len(),
        order[end] < size,
        removal_seen(before, order, end, size),
        after == before.update(order[end] as int, true),
    ensures removal_seen(after, order, end + 1, size),
{
    assert forall|id: int| 0 <= id < size implies (#[trigger] after[id] <==>
        exists|p: int| 0 <= p < end + 1 && (#[trigger] order[p]) as int == id) by {
        if id == order[end] as int {
            assert(order[end] as int == id);
        } else if exists|p: int| 0 <= p < end + 1 && (#[trigger] order[p]) as int == id {
            let p = choose|p: int| 0 <= p < end + 1 && (#[trigger] order[p]) as int == id;
            assert(0 <= p < end && order[p] as int == id);
        }
    }
}

proof fn removal_order_set_size(sequence: Seq<usize>)
    requires sequence.no_duplicates(),
    ensures sequence.to_set().len() == sequence.len(),
    decreases sequence.len(),
{
    if sequence.len() == 0 {
        assert(sequence.to_set() =~= Set::<usize>::empty());
    } else {
        let prefix = sequence.drop_last();
        let last = sequence.last();
        assert(prefix.push(last) =~= sequence);
        assert(prefix.no_duplicates());
        assert(!prefix.contains(last));
        removal_order_set_size(prefix);
        assert(sequence.to_set() =~= prefix.to_set().insert(last));
        assert(!prefix.to_set().contains(last));
        vstd::set::lemma_set_insert_len(prefix.to_set(), last);
    }
}

pub proof fn removal_order_covers_source(order: Seq<usize>, count: usize)
    requires
        order.len() == count,
        forall|p: int| 0 <= p < order.len() ==> (#[trigger] order[p]) < count,
        forall|p: int, q: int| #![trigger order[p], order[q]]
            0 <= p < q < order.len() ==> order[p] != order[q],
    ensures forall|index: usize| index < count ==> #[trigger] order.contains(index),
{
    let indices = Seq::new(count as nat, |p: int| p as usize);
    let expected = indices.to_set();
    let actual = order.to_set();

    assert(order.no_duplicates()) by {
        assert forall|p: int, q: int| #![trigger order[p], order[q]]
            0 <= p < order.len() && 0 <= q < order.len() && p != q implies order[p] != order[q] by {};
    }
    assert forall|p: int, q: int| 0 <= p < q < count
        implies (#[trigger] indices[p]) != (#[trigger] indices[q]) by {};
    assert(indices.no_duplicates());
    removal_order_set_size(order);
    removal_order_set_size(indices);

    assert forall|index: usize| actual.contains(index) implies expected.contains(index) by {
        assert(order.contains(index));
        let p = choose|p: int| 0 <= p < order.len() && (#[trigger] order[p]) == index;
        assert(index < count);
        assert(indices[index as int] == index);
        assert(indices.contains(index));
    }
    assert(actual.subset_of(expected));
    assert(actual.len() == expected.len());
    vstd::set_lib::lemma_subset_equality(actual, expected);
    assert(actual =~= expected);
    assert forall|index: usize| index < count implies #[trigger] order.contains(index) by {
        assert(indices[index as int] == index);
        assert(indices.contains(index));
        assert(expected.contains(index));
        assert(actual.contains(index));
    }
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
