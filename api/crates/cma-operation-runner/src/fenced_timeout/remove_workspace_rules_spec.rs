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

pub open spec fn removal_offline_result(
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
        MemoryRemovalWitness::Numbered { lease, agent_revision, worktree, terminal_seq, .. } => {
            let facts = cma_sandbox_domain::lease::lease_facts(lease);
            let write_fence = facts.2;
            let origin = match facts.3 { Some(fence) => fence, None => write_fence };
            &&& facts.0.len() != 0 && facts.1 is DeleteAgent && facts.7 is Executing
            &&& 0 < origin <= write_fence && write_fence == agent.fence
            &&& *agent_revision == agent.revision && *terminal_seq == agent.terminal_seq
            &&& (tree matches Some(row) && worktree@ == row.id@)
        },
    };
    let matches_worktree_revision = witness matches MemoryRemovalWitness::Numbered { worktree_revision, .. }
        ==> (tree matches Some(row) && *worktree_revision == row.revision);
    result <==> matching_removed_worktree && matching_terminal_log && witness_agrees && matches_worktree_revision
        && settled.deleted && settled.work_settled
        && !settled.has_operation && !settled.has_requested_stop && !settled.has_active_turn
}

pub open spec fn removal_initial_parent_result<Parent, Error>(
    observed: Result<Option<Parent>, Error>, result: RemovalParentRead<Parent, Error>,
) -> bool {
    &&& (result is Missing <==> observed == Ok(None))
    &&& (result matches RemovalParentRead::Present(parent) ==> observed == Ok(Some(parent)))
    &&& (result matches RemovalParentRead::Unavailable(error) ==> observed == Err(error))
}

pub open spec fn removal_authority_observation_result<E>(
    observed: Result<bool, E>, result: RemovalAuthority,
) -> bool {
    &&& (result is Expired <==> observed is Err)
    &&& (result is ParentChanged <==> (observed matches Ok(changed) && changed))
    &&& (result is Current <==> (observed matches Ok(changed) && !changed))
}

pub open spec fn memory_removal_cascade_result(observed: &MemoryRemovalCascade<'_>, result: bool) -> bool {
    let exact_active_parent = observed.status is Active && observed.parent_unchanged
        && !observed.capturing && (observed.sandbox@, observed.owner@) == (observed.workspace_sandbox@, observed.workspace_owner@);
    let authorized_attempt = (observed.phase is Executing && observed.now_ms < observed.deadline_ms)
        || (observed.phase is FencingRollback && observed.target_present);
    result <==> observed.kind is RemoveWorkspace && authorized_attempt && exact_active_parent
}

pub open spec fn memory_removal_offline_result(
    status: SandboxStatus, phase: OpExecPhase, stopped: bool, terminal: bool,
    eligible_children: bool, result: MemoryRemovalOffline,
) -> bool {
    let retired_final = status is Retired && stopped && terminal;
    let paused_eligible = status is Paused && stopped && eligible_children
        && (terminal || phase is Executing);
    &&& (result is FinishRetired <==> retired_final)
    &&& (result is SettleRetained <==> paused_eligible)
    &&& (result is Wait <==> status is Paused && !paused_eligible)
    &&& (result is Refuse <==> !(status is Paused || retired_final))
}

#[verifier::prophetic]
pub open spec fn removal_provenance_has_one_answer<P, E, A: FnOnce() -> Result<P, E>>(provenance: A) -> bool {
    forall |first: Result<P, E>, second: Result<P, E>|
        #[trigger] provenance.ensures((), first) && #[trigger] provenance.ensures((), second)
        ==> first == second
}

#[verifier::prophetic]
pub open spec fn removal_inventory_reader_has_one_answer<'a, C: FnOnce() -> Vec<(&'a str, RemovalChildScope<'a>)>>(children: C) -> bool {
    forall |first: Vec<(&'a str, RemovalChildScope<'a>)>, second: Vec<(&'a str, RemovalChildScope<'a>)>|
        #[trigger] children.ensures((), first) && #[trigger] children.ensures((), second)
        ==> first@ == second@
}

#[verifier::prophetic]
pub open spec fn removal_request_reads_ready<'a, P, E, A: FnOnce() -> Result<P, E>, C: FnOnce() -> Vec<(&'a str, RemovalChildScope<'a>)>>(
    status: WorkspaceStatus, kind: MajorOpKind, provenance: A, children: C,
) -> bool {
    (status is Removing && kind is RemoveWorkspace) ==> {
        &&& provenance.requires(())
        &&& removal_provenance_has_one_answer(provenance)
        &&& ((exists |value: P| #[trigger] provenance.ensures((), Ok(value))) ==>
            children.requires(()) && removal_inventory_reader_has_one_answer(children))
    }
}

#[verifier::prophetic]
pub open spec fn removal_request_plan_result<'a, P, E, A: FnOnce() -> Result<P, E>, C: FnOnce() -> Vec<(&'a str, RemovalChildScope<'a>)>>(
    status: WorkspaceStatus, kind: MajorOpKind, scope: RemovalChildScope<'a>, provenance: A, children: C,
    result: Result<(P, Vec<(&'a str, RemovalChildScope<'a>)>), RemovalRequestError<E>>,
) -> bool {
    let eligible = status is Removing && kind is RemoveWorkspace;
    match result {
        Err(RemovalRequestError::Ineligible) => !eligible,
        Err(RemovalRequestError::Provenance(error)) => eligible && provenance.ensures((), Err(error)),
        Err(RemovalRequestError::ChildInventory) => {
            &&& eligible
            &&& (exists |value: P| #[trigger] provenance.ensures((), Ok(value)))
            &&& (exists |raw: Vec<(&'a str, RemovalChildScope<'a>)>, ordered: Seq<(&'a str, RemovalChildScope<'a>)>|
                children.ensures((), raw) && ordered_permutation(raw@, ordered)
                && !removal_inventory_prefix(scope, ordered, ordered.len() as int))
        },
        Ok((value, ordered)) => {
            &&& eligible
            &&& provenance.ensures((), Ok(value))
            &&& (exists |raw: Vec<(&'a str, RemovalChildScope<'a>)>|
                #[trigger] children.ensures((), raw) && ordered_permutation(raw@, ordered@)
                && removal_inventory_prefix(scope, ordered@, ordered@.len() as int))
        },
    }
}

pub open spec fn removal_inspection_result<Runtime, Inspection, Receive>(
    observed: Result<Runtime, Inspection>, result: Result<Runtime, RemovalRetry<Inspection, Receive>>,
) -> bool {
    &&& (result matches Ok(runtime) ==> observed == Ok(runtime))
    &&& (result matches Err(reason) ==> (observed matches Err(error) && reason == RemovalRetry::Inspection(error)))
}

pub open spec fn removal_publication_entry_result(
    status: WorkspaceStatus, lease: &ActiveOpLease, now_ms: i64,
    workspace_sandbox: &str, workspace_owner: &str, parent_sandbox: &str, parent_owner: &str,
    result: bool,
) -> bool {
    let fields = cma_sandbox_domain::lease::lease_facts(lease);
    result <==> status is Removing && fields.1 is RemoveWorkspace
        && (fields.7 is FencingRollback || now_ms < fields.6)
        && (workspace_sandbox@, workspace_owner@) == (parent_sandbox@, parent_owner@)
}

pub open spec fn removal_victim_rows_terminal(
    agents: Seq<(&str, AgentStatus)>, worktrees: Seq<(&str, WorktreeStatus)>,
) -> bool {
    &&& (forall |i: int| 0 <= i < agents.len() ==> (#[trigger] agents[i]).1 is Deleted)
    &&& (forall |i: int| 0 <= i < worktrees.len() ==> (#[trigger] worktrees[i]).1 is Removed)
}

pub open spec fn removal_admitted_rosters<'a>(answer: Option<(Vec<&'a str>, Vec<&'a str>)>)
    -> Option<(Seq<&'a str>, Seq<&'a str>)>
{
    match answer {
        None => None,
        Some((agents, worktrees)) => Some((agents@, worktrees@)),
    }
}

#[verifier::prophetic]
pub open spec fn removal_admitted_reader_has_one_answer<'a, Reader: FnOnce() -> Option<(Vec<&'a str>, Vec<&'a str>)>>(read_admitted: Reader) -> bool {
    forall |first: Option<(Vec<&'a str>, Vec<&'a str>)>, second: Option<(Vec<&'a str>, Vec<&'a str>)>|
        #[trigger] read_admitted.ensures((), first) && #[trigger] read_admitted.ensures((), second)
        ==> removal_admitted_rosters(first) == removal_admitted_rosters(second)
}

#[verifier::prophetic]
pub open spec fn removal_publication_victim_reader_ready<'a, Reader: FnOnce() -> Option<(Vec<&'a str>, Vec<&'a str>)>>(
    agents: Seq<(&'a str, AgentStatus)>, worktrees: Seq<(&'a str, WorktreeStatus)>, read_admitted: Reader,
) -> bool {
    removal_victim_rows_terminal(agents, worktrees) ==>
        read_admitted.requires(()) && removal_admitted_reader_has_one_answer(read_admitted)
}

#[verifier::prophetic]
pub open spec fn removal_publication_victims_result<'a, Reader: FnOnce() -> Option<(Vec<&'a str>, Vec<&'a str>)>>(
    agents: Seq<(&'a str, AgentStatus)>, worktrees: Seq<(&'a str, WorktreeStatus)>, read_admitted: Reader, result: bool,
) -> bool {
    let agent_ids = agents.map_values(|row: (&str, AgentStatus)| row.0);
    let worktree_ids = worktrees.map_values(|row: (&str, WorktreeStatus)| row.0);
    if removal_victim_rows_terminal(agents, worktrees) {
        exists |admitted: Option<(Vec<&'a str>, Vec<&'a str>)>| #[trigger] read_admitted.ensures((), admitted)
            && result == (admitted matches Some((a, w))
                && crate::removal::same_victim_ids(a@, agent_ids)
                && crate::removal::same_victim_ids(w@, worktree_ids))
    } else {
        !result
    }
}

pub open spec fn memory_parent_has_stopped_work(parent: &MemoryRemovalOfflineParent<'_>) -> bool {
    !parent.has_runtime && !parent.has_in_flight_operation && !parent.has_reserved_runtime
        && !parent.has_capture && !parent.archive_pending
}

#[verifier::prophetic]
pub open spec fn memory_retirement_validator_has_one_answer<F: FnOnce() -> bool>(validate_retired: F) -> bool {
    !(validate_retired.ensures((), true) && validate_retired.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn memory_removal_retirement_check_ready<F: FnOnce() -> bool>(
    parent: &MemoryRemovalOfflineParent<'_>, validate_retired: F,
) -> bool {
    memory_parent_has_stopped_work(parent) && parent.status is Retired && parent.retired_at is Some
        ==> validate_retired.requires(()) && memory_retirement_validator_has_one_answer(validate_retired)
}

#[verifier::prophetic]
pub open spec fn memory_removal_parent_stopped_result<F: FnOnce() -> bool>(
    parent: &MemoryRemovalOfflineParent<'_>, validate_retired: F, result: bool,
) -> bool {
    let paused_fence_is_valid = parent.lease matches Some(lease) && {
        let facts = cma_sandbox_domain::lease::lease_facts(lease);
        let origin = match facts.3 { Some(number) => number, None => facts.2 };
        &&& (facts.1 is PauseSandbox || facts.1 is ReviveSandbox || facts.1 is UpdateSandboxImage)
        &&& facts.0.len() > 0 && facts.4.len() > 0
        &&& 0 < origin <= facts.2
    };
    let may_validate = memory_parent_has_stopped_work(parent) && parent.status is Retired && parent.retired_at is Some;
    &&& (may_validate ==> validate_retired.ensures((), result))
    &&& (!may_validate ==> (result <==> (memory_parent_has_stopped_work(parent) && parent.status is Paused
        && parent.has_home_attachment && paused_fence_is_valid)))
}

}
