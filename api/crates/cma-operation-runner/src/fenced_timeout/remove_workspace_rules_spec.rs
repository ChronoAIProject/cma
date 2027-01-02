use cma_runtime_wire::fenced::{reply_view, request_view};
use cma_types::content_digest::order::ordered_permutation;

verus! {

pub open spec fn removal_reply_result<S, E>(
    request: &RequestIdentity<'_, RemoveWorkspacePayloadWithSlots<S>>,
    observed: &RemovalReply<'_, E>,
    result: RemovalReplyAction<E>,
) -> bool {
    let exact = observed matches RemovalReply::Receipt(reply) && {
        let (expected_fence, expected) = request_view(request);
        let (reported_fence, reported) = reply_view(reply);
        (expected_fence, expected.rt_op_id@, expected.workspace_id@)
            == (reported_fence, reported.rt_op_id@, reported.workspace_id@)
    };
    &&& (result is Publish <==> exact)
    &&& (result is Conflict <==> !exact && !(observed is Unavailable))
    &&& (observed matches RemovalReply::Unavailable(error) ==> result == RemovalReplyAction::TryOffline(*error))
}

pub open spec fn removal_offline_result(
    status: SandboxStatus, parent_owner: &str, workspace_owner: &str, result: bool,
) -> bool {
    result <==> parent_owner@ == workspace_owner@ && (status is Paused || status is Retired)
}

pub open spec fn removal_parent_result(
    authority: RemovalAuthority,
    parent: RemovalParent<'_>,
    workspace_owner: &str,
    result: RemovalParentAction,
) -> bool {
    let own_offline_parent = parent.owner@ == workspace_owner@ && !parent.capturing && !parent.archive_pending;
    &&& (result is AuthorityExpired <==> authority is Expired)
    &&& (result is ParentChanged <==> authority is ParentChanged)
    &&& (result is OfflineChildrenPending <==> authority is Current && own_offline_parent && parent.status is Paused)
    &&& (result is RuntimeUnavailable <==> authority is Current && own_offline_parent && parent.status is Pausing)
    &&& (result is Conflict <==> authority is Current && (parent.archive_pending || parent.status is Retired))
    &&& (result is ReadOperation <==> authority is Current
        && !parent.archive_pending && !(parent.status is Retired)
        && !(own_offline_parent && (parent.status is Paused || parent.status is Pausing)))
}

pub open spec fn removal_children_result<T>(
    phase: OpExecPhase, budget: Option<T>, status: SandboxStatus, result: RemovalChildrenAction,
) -> bool {
    let may_continue = phase is FencingRollback || budget is Some;
    &&& (result is Fence <==> !may_continue)
    &&& (result is Advance <==> may_continue && status is Active)
    &&& (result is Wait <==> may_continue && !(status is Active))
}

pub open spec fn removal_send_result<T>(
    phase: OpExecPhase, budget: Option<T>, result: RemovalSend<T>,
) -> bool {
    &&& (result == RemovalSend::Probe(5) <==> phase is FencingRollback)
    &&& (result is Probe ==> result == RemovalSend::Probe(5))
    &&& (result is Fence <==> phase is Executing && budget is None)
    &&& (result is Forward <==> phase is Executing && budget is Some)
    &&& (result matches RemovalSend::Forward(remaining) ==> budget == Some(remaining))
}

pub open spec fn removal_request_result(status: WorkspaceStatus, kind: MajorOpKind, result: bool) -> bool {
    result <==> status is Removing && kind is RemoveWorkspace
}

pub open spec fn inventory_child_matches(
    workspace: RemovalChildScope<'_>,
    children: Seq<(&str, RemovalChildScope<'_>)>,
    index: int,
) -> bool {
    let scope = children[index].1;
    &&& (scope.workspace_id@, scope.sandbox_id@, scope.owner@)
        == (workspace.workspace_id@, workspace.sandbox_id@, workspace.owner@)
    &&& (index > 0 ==> children[index - 1].0@ != children[index].0@)
}

pub open spec fn removal_inventory_prefix(
    workspace: RemovalChildScope<'_>,
    children: Seq<(&str, RemovalChildScope<'_>)>,
    end: int,
) -> bool {
    forall |index: int| 0 <= index < end ==> #[trigger] inventory_child_matches(workspace, children, index)
}

pub open spec fn removal_inventory_result(
    workspace: RemovalChildScope<'_>,
    input: Seq<(&str, RemovalChildScope<'_>)>,
    output: Seq<(&str, RemovalChildScope<'_>)>,
    result: bool,
) -> bool {
    &&& ordered_permutation(input, output)
    &&& (result <==> removal_inventory_prefix(workspace, output, output.len() as int))
}

pub open spec fn removal_pin_children_result(
    admitted: &[&str], observed: &[&str], terminal: bool, result: bool,
) -> bool {
    result <==> terminal && crate::removal::same_victim_ids(admitted@, observed@)
}

pub open spec fn removal_pin_target_result(
    phase: OpExecPhase, now_ms: i64, deadline_ms: i64,
    pinned: Option<PublicationTarget<'_>>, target: &PublicationTarget<'_>, result: bool,
) -> bool {
    result <==> match pinned {
        None => phase is Executing && now_ms < deadline_ms,
        Some(prior) => (prior.runtime@, prior.generation, prior.boot@, prior.home@)
            == (target.runtime@, target.generation, target.boot@, target.home@),
    }
}

pub open spec fn removal_publication_result(
    kind: MajorOpKind, phase: OpExecPhase, now_ms: i64, deadline_ms: i64, terminal: bool, result: bool,
) -> bool {
    result <==> kind is RemoveWorkspace && terminal && (now_ms < deadline_ms || phase is FencingRollback)
}

pub open spec fn removal_fence_result(phase: OpExecPhase, now_ms: i64, deadline_ms: i64, result: bool) -> bool {
    result <==> phase is Executing && deadline_ms <= now_ms
}

pub open spec fn removal_sample_result(phase: OpExecPhase, result: bool) -> bool {
    result <==> phase is Executing
}

pub open spec fn removal_pre_pin_result<T>(observed: RemovalPrePin<T>, result: RemovalPrePinAction<T>) -> bool {
    &&& (result is RescheduleChildren <==> observed == RemovalPrePin::Children(None))
    &&& (result is RetryOwner <==> observed == RemovalPrePin::Owner(None))
    &&& (result matches RemovalPrePinAction::Proceed(value)
        ==> observed == RemovalPrePin::Children(Some(value)) || observed == RemovalPrePin::Owner(Some(value)))
}

pub open spec fn removal_offline_offer_result(
    parent: Option<RemovalParent<'_>>, workspace_owner: &str, result: bool,
) -> bool {
    result <==> (parent matches Some(parent)
        && parent.owner@ == workspace_owner@
        && (parent.status is Paused || parent.status is Retired))
}

pub open spec fn removal_offline_completion_result(answer: Option<bool>, result: bool) -> bool {
    result <==> (answer matches Some(settled) && settled)
}

pub open spec fn removal_unavailable_result<E>(offline_answer: Option<bool>, error: E, result: RemovalUnavailability<E>) -> bool {
    let settled = offline_answer matches Some(confirmed) && confirmed;
    &&& (result is Settled <==> settled)
    &&& (result matches RemovalUnavailability::Retry(original) ==> original == error)
}

pub open spec fn memory_removal_child_result(
    agent: &MemoryRemovalAgent<'_>,
    tree: &Option<MemoryRemovalWorktree<'_>>,
    log: &Option<MemoryRemovalLog<'_>>,
    witness: &MemoryRemovalWitness<'_>,
    result: bool,
) -> bool {
    let settled = agent.settled;
    let matching_terminal_log = log matches Some(entry)
        && entry.deleted && entry.agent@ == agent.id@ && entry.seq == agent.terminal_seq
        && (agent.deleted_at matches Some(at) && at@ == entry.appended_at@);
    let matching_removed_worktree = tree matches Some(row) && row.removed
        && (row.agent matches Some(id) && id@ == agent.id@)
        && (row.scope.workspace_id@, row.scope.sandbox_id@, row.scope.owner@)
            == (agent.scope.workspace_id@, agent.scope.sandbox_id@, agent.scope.owner@);
    let witness_agrees = match witness {
        MemoryRemovalWitness::Historical { parsed_deleted_at } => agent.fence == 0 && parsed_deleted_at is Some,
        MemoryRemovalWitness::Numbered { lease, agent_revision, worktree, worktree_revision, terminal_seq } => {
            let facts = cma_sandbox_domain::lease::lease_facts(lease);
            let write_fence = facts.2;
            let origin = match facts.3 { Some(fence) => fence, None => write_fence };
            &&& facts.0.len() != 0 && facts.1 is DeleteAgent && facts.7 is Executing
            &&& 0 < origin <= write_fence && write_fence == agent.fence
            &&& *agent_revision == agent.revision && *terminal_seq == agent.terminal_seq
            &&& (tree matches Some(row) && worktree@ == row.id@ && *worktree_revision == row.revision)
        },
    };
    result <==> matching_removed_worktree && matching_terminal_log && witness_agrees
        && settled.deleted && settled.work_settled
        && !settled.has_operation && !settled.has_requested_stop && !settled.has_active_turn
}

}
