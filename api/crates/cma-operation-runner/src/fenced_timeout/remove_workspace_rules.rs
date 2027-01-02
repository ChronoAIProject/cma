//! Decisions between the durable observations of one Workspace removal.

use crate::writer::{publication_target_matches, PublicationTarget};
use cma_runtime_wire::fenced::{ReplyEvidence, RequestIdentity};
use cma_runtime_wire::wire::v4::{RemoveWorkspacePayloadWithSlots, RemoveWorkspaceReceipt};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    status::{AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus},
};
use cma_types::content_digest::order::sort_entries;

use crate::removal::{
    removal_child_belongs, removal_receipt_matches, removal_victims_match, RemovalChildScope,
    RemovalVictims,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("remove_workspace_rules_spec.rs");

/// What the timed receive observed under the Sandbox owner's custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RemovalReply<'a, E> {
    Receipt(ReplyEvidence<'a, RemoveWorkspaceReceipt>),
    StaleFence,
    Unavailable(E),
}

/// What a receive permits the worker to do next.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum RemovalReplyAction<E> {
    Publish,
    Conflict,
    TryOffline(E),
}

/// Rule — Only an exact typed receipt permits publication. Stale custody or
/// changed receipt identity conflicts. An unavailable result keeps its error
/// and permits a fresh offline check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_reply_result(&request, &observed, result)))]
pub fn removal_reply<S, E>(
    request: RequestIdentity<'_, RemoveWorkspacePayloadWithSlots<S>>,
    observed: RemovalReply<'_, E>,
) -> RemovalReplyAction<E> {
    match observed {
        RemovalReply::Receipt(receipt) => {
            if removal_receipt_matches(request, receipt) {
                RemovalReplyAction::Publish
            } else {
                RemovalReplyAction::Conflict
            }
        }
        RemovalReply::StaleFence => RemovalReplyAction::Conflict,
        RemovalReply::Unavailable(error) => RemovalReplyAction::TryOffline(error),
    }
}

/// The outcome of the current Workspace work authority read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum RemovalAuthority {
    Expired,
    ParentChanged,
    Current,
}

/// Evidence read from the parent after the initial offline attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RemovalParent<'a> {
    pub status: SandboxStatus,
    pub owner: &'a str,
    pub capturing: bool,
    pub archive_pending: bool,
}

/// The next step after the parent and work authority observations.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum RemovalParentAction {
    AuthorityExpired,
    ParentChanged,
    OfflineChildrenPending,
    RuntimeUnavailable,
    Conflict,
    ReadOperation,
}

/// Rule — Current work authority and its parent witness have priority. An
/// owned parent settling offline or pausing gives its specific retry. A
/// pending archive or retirement then blocks all runtime removal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_parent_result(authority, parent, workspace_owner, result)))]
pub fn removal_parent_action(
    authority: RemovalAuthority,
    parent: RemovalParent<'_>,
    workspace_owner: &str,
) -> RemovalParentAction {
    match authority {
        RemovalAuthority::Expired => return RemovalParentAction::AuthorityExpired,
        RemovalAuthority::ParentChanged => return RemovalParentAction::ParentChanged,
        RemovalAuthority::Current => {}
    }
    if parent.owner == workspace_owner && !parent.capturing && !parent.archive_pending {
        match parent.status {
            SandboxStatus::Paused => return RemovalParentAction::OfflineChildrenPending,
            SandboxStatus::Pausing => return RemovalParentAction::RuntimeUnavailable,
            _ => {}
        }
    }
    if parent.archive_pending || matches!(parent.status, SandboxStatus::Retired) {
        RemovalParentAction::Conflict
    } else {
        RemovalParentAction::ReadOperation
    }
}

/// The first budget observation authorizes either fencing, advancing children,
/// or waiting before a runtime is inspected.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum RemovalChildrenAction {
    Fence,
    Advance,
    Wait,
}

/// Rule — A failed executing budget precedes all child work. With a
/// usable budget or a rollback claim, only an Active parent advances children.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_children_result(phase, budget, status, result)))]
pub fn removal_children_action<T>(
    phase: OpExecPhase,
    budget: Option<T>,
    status: SandboxStatus,
) -> RemovalChildrenAction {
    if matches!(phase, OpExecPhase::Executing) && budget.is_none() {
        RemovalChildrenAction::Fence
    } else if matches!(status, SandboxStatus::Active) {
        RemovalChildrenAction::Advance
    } else {
        RemovalChildrenAction::Wait
    }
}

/// The budget result after the target pin and a fresh work authority check.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum RemovalSend<T> {
    Fence,
    Forward(T),
    Probe(u64),
}

/// Rule — Rollback probes the original operation under its fixed probe budget.
/// Forward work uses the new clock sample, or fences when that budget failed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_send_result(phase, budget, result)))]
pub fn removal_send_action<T>(phase: OpExecPhase, budget: Option<T>) -> RemovalSend<T> {
    match (phase, budget) {
        (OpExecPhase::FencingRollback, _) => RemovalSend::Probe(5),
        (OpExecPhase::Executing, Some(remaining)) => RemovalSend::Forward(remaining),
        (OpExecPhase::Executing, None) => RemovalSend::Fence,
    }
}

/// Rule — Construct a removal request only for a Removing Workspace with the
/// RemoveWorkspace operation. Check this before collecting provenance or children.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_request_result(status, kind, result)))]
pub fn removal_request_eligible(status: WorkspaceStatus, kind: MajorOpKind) -> bool {
    matches!(status, WorkspaceStatus::Removing) && matches!(kind, MajorOpKind::RemoveWorkspace)
}

/// Rule — Order the exact input by original Agent ID. Accept the inventory only
/// when the ordered roster contains unique IDs and all children belong to this
/// Workspace, Sandbox and owner. Keep each ID paired with its original scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures removal_inventory_result(workspace, old(children)@, final(children)@, result),
))]
pub fn order_removal_children(
    workspace: RemovalChildScope<'_>,
    children: &mut [(&str, RemovalChildScope<'_>)],
) -> bool {
    sort_entries(children);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= children.len(),
        removal_inventory_prefix(workspace, children@, index as int),
        ordered_permutation(old(children)@, children@),
        decreases children.len() - index
    ))]
    while index < children.len() {
        let (id, scope) = children[index];
        if !removal_child_belongs(workspace, scope) || (index > 0 && children[index - 1].0 == id) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!inventory_child_matches(workspace, children@, index as int));
                assert(!removal_inventory_prefix(workspace, children@, children@.len() as int));
            }
            return false;
        }
        index += 1;
    }
    true
}

/// Rule — A pin can use the same admitted Agent sequence only while the
/// current store transaction or lock observes terminal child deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_pin_children_result(admitted, observed, terminal, result)))]
pub fn removal_pin_children(admitted: &[&str], observed: &[&str], terminal: bool) -> bool {
    removal_victims_match(
        RemovalVictims {
            agents: admitted,
            worktrees: &[],
        },
        RemovalVictims {
            agents: observed,
            worktrees: &[],
        },
    ) && terminal
}

/// Rule — Keep an exact prior pin in either phase. A missing pin is writable
/// only in forward execution strictly before the deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_pin_target_result(phase, now_ms, deadline_ms, pinned, &target, result)))]
pub fn removal_pin_target(
    phase: OpExecPhase,
    now_ms: i64,
    deadline_ms: i64,
    pinned: Option<PublicationTarget<'_>>,
    target: PublicationTarget<'_>,
) -> bool {
    if pinned.is_none() {
        matches!(phase, OpExecPhase::Executing) && now_ms < deadline_ms
    } else {
        publication_target_matches(pinned, target)
    }
}

/// Rule — Publish a terminal removal only after the applicable deadline and
/// kind guards and the finality check on the exact admitted victims agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_publication_result(kind, phase, now_ms, deadline_ms, terminal, result)))]
pub fn removal_publication_allowed(
    kind: MajorOpKind,
    phase: OpExecPhase,
    now_ms: i64,
    deadline_ms: i64,
    terminal: bool,
) -> bool {
    matches!(kind, MajorOpKind::RemoveWorkspace)
        && (matches!(phase, OpExecPhase::FencingRollback) || now_ms < deadline_ms)
        && terminal
}

/// Rule — Fence an executing removal at its deadline or later.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_fence_result(phase, now_ms, deadline_ms, result)))]
pub fn removal_fence_expired(phase: OpExecPhase, now_ms: i64, deadline_ms: i64) -> bool {
    matches!(phase, OpExecPhase::Executing) && now_ms >= deadline_ms
}

/// Rule — A rollback probes its pinned effect without sampling a forward budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_sample_result(phase, result)))]
pub fn removal_samples_forward_budget(phase: OpExecPhase) -> bool {
    matches!(phase, OpExecPhase::Executing)
}

/// Which observation the worker still needs before it can pin.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RemovalPrePin<T> {
    Children(Option<T>),
    Owner(Option<T>),
}

/// The exact observed value to use, or the existing wait for its stage.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum RemovalPrePinAction<T> {
    Proceed(T),
    RescheduleChildren,
    RetryOwner,
}

/// Rule — A present child set or owner advances unchanged. A missing child
/// set schedules another child pass, and a missing owner defers custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_pre_pin_result(observed, result)))]
pub fn removal_pre_pin<T>(observed: RemovalPrePin<T>) -> RemovalPrePinAction<T> {
    match observed {
        RemovalPrePin::Children(Some(value)) | RemovalPrePin::Owner(Some(value)) => {
            RemovalPrePinAction::Proceed(value)
        }
        RemovalPrePin::Children(None) => RemovalPrePinAction::RescheduleChildren,
        RemovalPrePin::Owner(None) => RemovalPrePinAction::RetryOwner,
    }
}

/// Rule — The offline writer may be tried only for an observed, owned Paused
/// or Retired parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_offline_result(parent, workspace_owner, result)))]
pub fn removal_offline_eligible(parent: Option<RemovalParent<'_>>, workspace_owner: &str) -> bool {
    match parent {
        Some(parent) => {
            matches!(
                parent.status,
                SandboxStatus::Paused | SandboxStatus::Retired
            ) && parent.owner == workspace_owner
        }
        None => false,
    }
}

/// Rule — Only a store answer confirming that this Workspace was removed
/// completes the attempt. A skipped or pending write does not finish it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_offline_completion_result(answer, result)))]
pub fn removal_offline_completion(answer: Option<bool>) -> bool {
    matches!(answer, Some(true))
}

/// Whether a failed receive settled offline or still needs its error retried.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum RemovalUnavailability<E> {
    Settled,
    Retry(E),
}

/// Rule — A successful offline write settles an unavailable runtime attempt.
/// Otherwise retry with the original unavailable result unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_unavailable_result(offline_answer, error, result)))]
pub fn removal_after_unavailable<E>(
    offline_answer: Option<bool>,
    error: E,
) -> RemovalUnavailability<E> {
    match offline_answer {
        Some(true) => RemovalUnavailability::Settled,
        Some(false) | None => RemovalUnavailability::Retry(error),
    }
}

/// The removal subject and its terminal Agent facts, read from the same row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryRemovalAgent<'a> {
    pub id: &'a str,
    pub scope: RemovalChildScope<'a>,
    pub revision: u64,
    pub fence: u64,
    pub terminal_seq: u64,
    pub deleted_at: Option<&'a str>,
    pub settled: crate::removal::ChildDeleteState,
}

/// The linked Worktree row found under the Agent's Worktree ID.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryRemovalWorktree<'a> {
    pub id: &'a str,
    pub scope: RemovalChildScope<'a>,
    pub agent: Option<&'a str>,
    pub revision: u64,
    pub removed: bool,
}

/// The last log entry observed for the Agent in the same locked state.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryRemovalLog<'a> {
    pub agent: &'a str,
    pub seq: u64,
    pub appended_at: &'a str,
    pub deleted: bool,
}

/// The exact persisted witness, or the timestamp parser's observation for a
/// legacy Agent with no numbered Delete witness.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryRemovalWitness<'a> {
    Historical {
        parsed_deleted_at: Option<u64>,
    },
    Numbered {
        lease: &'a cma_sandbox_domain::lease::ActiveOpLease,
        agent_revision: u64,
        worktree: &'a str,
        worktree_revision: u64,
        terminal_seq: u64,
    },
}

/// Rule — Memory deletion finality joins the linked removed Worktree, settled
/// Agent, exact terminal log and its original historical or numbered witness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_removal_child_result(&agent, &tree, &log, &witness, result)))]
pub fn memory_removal_child_terminal(
    agent: MemoryRemovalAgent<'_>,
    tree: Option<MemoryRemovalWorktree<'_>>,
    log: Option<MemoryRemovalLog<'_>>,
    witness: MemoryRemovalWitness<'_>,
) -> bool {
    let Some(tree) = tree else { return false };
    if !tree.removed
        || !matches!(tree.agent, Some(id) if id == agent.id)
        || !removal_child_belongs(agent.scope, tree.scope)
        || !crate::removal::removal_child_is_settled(agent.settled)
    {
        return false;
    }
    let Some(log) = log else { return false };
    if !log.deleted
        || log.agent != agent.id
        || log.seq != agent.terminal_seq
        || !matches!(agent.deleted_at, Some(deleted_at) if deleted_at == log.appended_at)
    {
        return false;
    }
    match witness {
        MemoryRemovalWitness::Historical { parsed_deleted_at } => {
            agent.fence == 0 && parsed_deleted_at.is_some()
        }
        MemoryRemovalWitness::Numbered {
            lease,
            agent_revision,
            worktree,
            worktree_revision,
            terminal_seq,
        } => {
            let lease = lease.observe();
            lease.fence > 0
                && agent.fence == lease.fence
                && matches!(lease.kind, MajorOpKind::DeleteAgent)
                && matches!(lease.phase, OpExecPhase::Executing)
                && !lease.id.is_empty()
                && lease.origin > 0
                && lease.origin <= lease.fence
                && agent_revision == agent.revision
                && worktree == tree.id
                && worktree_revision == tree.revision
                && terminal_seq == agent.terminal_seq
        }
    }
}

/// The outcome of the first store read in a removal attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum RemovalParentRead<Parent, Error> {
    Present(Parent),
    Missing,
    Unavailable(Error),
}

/// Rule — Preserve the store error first. An absent successful read refuses
/// the attempt as missing. An observed parent advances unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_initial_parent_result(observed, result)))]
pub fn removal_initial_parent<Parent, Error>(
    observed: Result<Option<Parent>, Error>,
) -> RemovalParentRead<Parent, Error> {
    match observed {
        Ok(Some(parent)) => RemovalParentRead::Present(parent),
        Ok(None) => RemovalParentRead::Missing,
        Err(error) => RemovalParentRead::Unavailable(error),
    }
}

/// Rule — A failed work authority read wins before any parent comparison.
/// Successful comparison authorizes the current parent only if none changed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_authority_observation_result(observed, result)))]
pub fn removal_authority_observation<E>(observed: Result<bool, E>) -> RemovalAuthority {
    match observed {
        Err(_) => RemovalAuthority::Expired,
        Ok(true) => RemovalAuthority::ParentChanged,
        Ok(false) => RemovalAuthority::Current,
    }
}

/// The exact parent coordinates and removal phase observed under the state lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryRemovalCascade<'a> {
    pub status: SandboxStatus,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub workspace_sandbox: &'a str,
    pub workspace_owner: &'a str,
    pub capturing: bool,
    pub parent_unchanged: bool,
    pub phase: OpExecPhase,
    pub kind: MajorOpKind,
    pub now_ms: i64,
    pub deadline_ms: i64,
    pub target_present: bool,
}

/// Rule — Only the exact locked Active parent can advance this removal. Forward
/// custody must be inside the deadline. Rollback must already have a target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_removal_cascade_result(&observed, result)))]
pub fn memory_removal_may_advance(observed: MemoryRemovalCascade<'_>) -> bool {
    let eligible_phase = match observed.phase {
        OpExecPhase::Executing => observed.now_ms < observed.deadline_ms,
        OpExecPhase::FencingRollback => observed.target_present,
    };
    eligible_phase
        && matches!(observed.kind, MajorOpKind::RemoveWorkspace)
        && matches!(observed.status, SandboxStatus::Active)
        && observed.sandbox == observed.workspace_sandbox
        && observed.owner == observed.workspace_owner
        && !observed.capturing
        && observed.parent_unchanged
}

/// What can follow a qualified offline parent and the validated admitted set.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum MemoryRemovalOffline {
    Refuse,
    Wait,
    FinishRetired,
    SettleRetained,
}

/// Rule — A verified Retired parent requires terminal children. An offline
/// retained parent may settle pending children only during forward execution.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_removal_offline_result(status, phase, stopped, terminal, eligible_children, result)))]
pub fn memory_removal_offline(
    status: SandboxStatus,
    phase: OpExecPhase,
    stopped: bool,
    terminal: bool,
    eligible_children: bool,
) -> MemoryRemovalOffline {
    match status {
        SandboxStatus::Retired if stopped && terminal => MemoryRemovalOffline::FinishRetired,
        SandboxStatus::Retired => MemoryRemovalOffline::Refuse,
        SandboxStatus::Paused
            if stopped
                && eligible_children
                && (terminal || matches!(phase, OpExecPhase::Executing)) =>
        {
            MemoryRemovalOffline::SettleRetained
        }
        SandboxStatus::Paused => MemoryRemovalOffline::Wait,
        _ => MemoryRemovalOffline::Refuse,
    }
}

/// The first refusal in assembling a removal request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum RemovalRequestError<E> {
    Ineligible,
    Provenance(E),
    ChildInventory,
}

/// Rule — Qualify the removal before resolving provenance. Preserve its exact
/// error, and collect and validate the child inventory only after it succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires removal_request_reads_ready(status, kind, provenance, children),
    ensures removal_request_plan_result(status, kind, scope, provenance, children, result),
))]
pub fn plan_removal_request<'a, P, E>(
    status: WorkspaceStatus,
    kind: MajorOpKind,
    scope: RemovalChildScope<'a>,
    provenance: impl FnOnce() -> Result<P, E>,
    children: impl FnOnce() -> Vec<(&'a str, RemovalChildScope<'a>)>,
) -> Result<(P, Vec<(&'a str, RemovalChildScope<'a>)>), RemovalRequestError<E>> {
    if !removal_request_eligible(status, kind) {
        return Err(RemovalRequestError::Ineligible);
    }
    let observed_provenance = match provenance() {
        Ok(provenance) => provenance,
        Err(error) => return Err(RemovalRequestError::Provenance(error)),
    };
    let mut inventory = children();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { let ghost original = inventory; }
    if !order_removal_children(scope, &mut inventory) {
        return Err(RemovalRequestError::ChildInventory);
    }
    Ok((observed_provenance, inventory))
}

use super::remove_workspace::RemovalRetry;

/// Rule — Build only from the inspected runtime. On refusal carry the exact
/// inspection error to the existing retry before any request is constructed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_inspection_result(observed, result)))]
pub fn removal_inspection<Runtime, Inspection, Receive>(
    observed: Result<Runtime, Inspection>,
) -> Result<Runtime, RemovalRetry<Inspection, Receive>> {
    match observed {
        Ok(runtime) => Ok(runtime),
        Err(error) => Err(RemovalRetry::Inspection(error)),
    }
}

/// Rule — Only the removal of this parent's Workspace can enter the terminal
/// transaction. The Executing cutoff is strict. The rollback probe uses the
/// retained target and may publish after that cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures removal_publication_entry_result(status, lease, now_ms, workspace_sandbox, workspace_owner, parent_sandbox, parent_owner, result),
))]
pub fn removal_publication_entry(
    status: WorkspaceStatus,
    lease: &ActiveOpLease,
    now_ms: i64,
    workspace_sandbox: &str,
    workspace_owner: &str,
    parent_sandbox: &str,
    parent_owner: &str,
) -> bool {
    let lease = lease.observe();
    removal_request_eligible(status, lease.kind)
        && !removal_fence_expired(lease.phase, now_ms, lease.deadline_ms)
        && workspace_sandbox == parent_sandbox
        && workspace_owner == parent_owner
}

/// Rule — Read the stored roster only after all actual victim rows qualify as
/// terminal. Both ordered ID lists must exactly match the admitted roster.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires removal_publication_victim_reader_ready(agents@, worktrees@, read_admitted),
    ensures removal_publication_victims_result(agents@, worktrees@, read_admitted, result),
))]
pub fn removal_publication_victims<'a>(
    agents: &[(&'a str, AgentStatus)],
    worktrees: &[(&'a str, WorktreeStatus)],
    read_admitted: impl FnOnce() -> Option<(Vec<&'a str>, Vec<&'a str>)>,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= agents.len(),
        forall |i: int| 0 <= i < index ==> (#[trigger] agents@[i]).1 is Deleted,
        decreases agents.len() - index,
    ))]
    while index < agents.len() {
        if !matches!(agents[index].1, AgentStatus::Deleted) {
            return false;
        }
        index += 1;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= worktrees.len(),
        forall |i: int| 0 <= i < agents@.len() ==> (#[trigger] agents@[i]).1 is Deleted,
        forall |i: int| 0 <= i < index ==> (#[trigger] worktrees@[i]).1 is Removed,
        decreases worktrees.len() - index,
    ))]
    while index < worktrees.len() {
        if !matches!(worktrees[index].1, WorktreeStatus::Removed) {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(removal_victim_rows_terminal(agents@, worktrees@));
    }
    let Some((admitted_agents, admitted_worktrees)) = read_admitted() else {
        return false;
    };
    let mut agent_ids = Vec::with_capacity(agents.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= agents.len(), agent_ids@.len() == index,
        forall |i: int| 0 <= i < index ==> #[trigger] agent_ids@[i] == agents@[i].0,
        decreases agents.len() - index,
    ))]
    while index < agents.len() {
        agent_ids.push(agents[index].0);
        index += 1;
    }
    let mut worktree_ids = Vec::with_capacity(worktrees.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= worktrees.len(), worktree_ids@.len() == index, agent_ids@.len() == agents@.len(),
        forall |i: int| 0 <= i < agents@.len() ==> #[trigger] agent_ids@[i] == agents@[i].0,
        forall |i: int| 0 <= i < index ==> #[trigger] worktree_ids@[i] == worktrees@[i].0,
        decreases worktrees.len() - index,
    ))]
    while index < worktrees.len() {
        worktree_ids.push(worktrees[index].0);
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(agent_ids@ =~= agents@.map_values(|row: (&str, AgentStatus)| row.0));
        assert(worktree_ids@ =~= worktrees@.map_values(|row: (&str, WorktreeStatus)| row.0));
        assert(read_admitted.ensures((), Some((admitted_agents, admitted_worktrees))));
    }
    removal_victims_match(
        RemovalVictims {
            agents: &admitted_agents,
            worktrees: &admitted_worktrees,
        },
        RemovalVictims {
            agents: &agent_ids,
            worktrees: &worktree_ids,
        },
    )
}

/// Facts from the locked parent used to qualify a claimed offline removal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryRemovalOfflineParent<'a> {
    pub status: SandboxStatus,
    pub has_runtime: bool,
    pub has_in_flight_operation: bool,
    pub has_reserved_runtime: bool,
    pub has_capture: bool,
    pub archive_pending: bool,
    pub has_home_attachment: bool,
    pub lease: Option<&'a ActiveOpLease>,
    pub retired_at: Option<&'a str>,
}

/// Rule — Refuse a parent with pending physical work. A paused parent needs
/// its exact retained-home fence. Retirement needs its timestamp and a valid
/// retired row, checked only after the physical guards and timestamp pass.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires memory_removal_retirement_check_ready(&parent, validate_retired),
    ensures memory_removal_parent_stopped_result(&parent, validate_retired, result),
))]
pub fn memory_removal_parent_stopped(
    parent: MemoryRemovalOfflineParent<'_>,
    validate_retired: impl FnOnce() -> bool,
) -> bool {
    if parent.has_runtime
        || parent.has_in_flight_operation
        || parent.has_reserved_runtime
        || parent.has_capture
        || parent.archive_pending
    {
        return false;
    }
    match parent.status {
        SandboxStatus::Paused => {
            let Some(lease) = parent.lease else {
                return false;
            };
            let lease = lease.observe();
            parent.has_home_attachment
                && matches!(
                    lease.kind,
                    MajorOpKind::PauseSandbox
                        | MajorOpKind::ReviveSandbox
                        | MajorOpKind::UpdateSandboxImage
                )
                && !lease.id.is_empty()
                && !lease.owner.is_empty()
                && lease.origin > 0
                && lease.origin <= lease.fence
        }
        SandboxStatus::Retired => parent.retired_at.is_some() && validate_retired(),
        _ => false,
    }
}
