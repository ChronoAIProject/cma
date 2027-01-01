//! Decide how a rolled back Create ends and which children fail with it.

use cma_kit_mongo::guarded::TransitionOutcome;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationResource, RollbackCause};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::OpExecPhase;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("create_terminal_rules_spec.rs");

/// The Create in rollback and the parent that its receipt names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RolledBackCreate<'a> {
    pub kind: MajorOpKind,
    pub sandbox_id: &'a str,
    pub parent_id: &'a str,
    pub parent_status: SandboxStatus,
    pub has_startup: bool,
}

/// Rule — A rollback ends only its own provisioning Sandbox. A prepared Create brings its startup, and no other Create does.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures rolled_back_create_rule(create, own)))]
pub fn rolled_back_create_is_own(create: RolledBackCreate<'_>) -> bool {
    create.sandbox_id == create.parent_id
        && matches!(create.parent_status, SandboxStatus::Provisioning)
        && matches!(create.kind, MajorOpKind::ClaimPreparedSandbox) == create.has_startup
}

/// Rule — Each cause of a rollback has its own public class and text.
#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures create_failure_rule(cause, failure)))]
pub fn create_failure(cause: RollbackCause) -> (&'static str, &'static str) {
    match cause {
        RollbackCause::Deadline => (
            "sandbox_create_timeout",
            "Sandbox creation did not complete",
        ),
        RollbackCause::EffectRefused => (
            "sandbox_create_refused",
            "Sandbox creation did not complete",
        ),
        RollbackCause::CreateCredentialExpiry => (
            "terminal_security",
            "The managed Sandbox credential expires within the safety margin",
        ),
    }
}

/// Rule — An ended Create says so when no Home is left. Otherwise the row keeps no such mark.
#[cfg_attr(verus_keep_ghost, verus_spec(mark => ensures no_home_mark_rule(home, mark)))]
pub fn no_home_mark<H>(home: Option<&H>) -> Option<bool> {
    match home {
        None => Some(true),
        Some(_) => None,
    }
}

/// The operation that gives the owner slot back.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SlotRelease<'a> {
    pub resource: &'a OperationResource,
    pub phase: OpExecPhase,
    pub kind: MajorOpKind,
    pub operation_id: &'a str,
    pub origin_fence: u64,
    pub fence: u64,
}

/// Rule — Only the rollback of a Create releases the owner slot, under its own operation and the fence that it started with.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures slot_release_rule(release, own)))]
pub fn slot_release_is_own(release: SlotRelease<'_>) -> bool {
    matches!(release.resource, OperationResource::Sandbox)
        && matches!(release.phase, OpExecPhase::FencingRollback)
        && matches!(
            release.kind,
            MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
        )
        && !release.operation_id.is_empty()
        && release.origin_fence != 0
        && release.origin_fence <= release.fence
}

/// How the stored parent is checked before its end is written.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParentCheck {
    /// Compare the parent, then lock the admission row of its owner.
    CompareAndLock,
    /// The parent has ended. Its lease and its receipt must be readable.
    ReadReceipt,
}

/// Rule — A provisioning parent is compared and its owner is locked. Every other parent has ended already and is only read.
#[cfg_attr(verus_keep_ghost, verus_spec(check => ensures parent_check_rule(status, check)))]
pub fn parent_check(status: SandboxStatus) -> ParentCheck {
    match status {
        SandboxStatus::Provisioning => ParentCheck::CompareAndLock,
        _ => ParentCheck::ReadReceipt,
    }
}

/// What the rollback observed of its parent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservedParent<'a, O, R, H> {
    pub owner: &'a str,
    pub origin: &'a O,
    pub revision: u64,
    pub runtime: &'a R,
    pub home: &'a H,
}

/// Rule — The stored parent is still the observed one: same owner, origin, revision, runtime and Home.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires
        reads_origin(stored, observed) ==> same_origin.requires((stored.origin, observed.origin))
            && one_comparison(same_origin, stored.origin, observed.origin),
        reads_runtime(stored, observed, same_origin) ==> same_runtime.requires((stored.runtime, observed.runtime))
            && one_comparison(same_runtime, stored.runtime, observed.runtime),
        reads_home(stored, observed, same_origin, same_runtime) ==> same_home.requires((stored.home, observed.home))
            && one_comparison(same_home, stored.home, observed.home),
    ensures parent_unchanged_rule(stored, observed, same_origin, same_runtime, same_home, same)
))]
pub fn parent_is_unchanged<O, R, H>(
    stored: &ObservedParent<'_, O, R, H>,
    observed: &ObservedParent<'_, O, R, H>,
    same_origin: impl FnOnce(&O, &O) -> bool,
    same_runtime: impl FnOnce(&R, &R) -> bool,
    same_home: impl FnOnce(&H, &H) -> bool,
) -> bool {
    stored.owner == observed.owner
        && same_origin(stored.origin, observed.origin)
        && stored.revision == observed.revision
        && same_runtime(stored.runtime, observed.runtime)
        && same_home(stored.home, observed.home)
}

/// What follows the write of the terminal row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalStep {
    /// The row had ended before. Its receipt must be this rollback.
    ConfirmReplay,
    /// End the children, the debts and the ledger in the same transaction.
    EndChildren,
    /// Nothing was written.
    Return,
}

/// Rule — Only a written terminal row ends the children. A replay is confirmed, and every other result returns as it is.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures terminal_step_rule(written, step)))]
pub fn terminal_step(written: Confirmed<()>) -> TerminalStep {
    match written {
        Confirmed::Applied(()) => TerminalStep::EndChildren,
        Confirmed::Replayed(()) => TerminalStep::ConfirmReplay,
        _ => TerminalStep::Return,
    }
}

/// Rule — Only a written end is committed. A refusal, a replay and an error end the transaction without a commit.
#[cfg_attr(verus_keep_ghost, verus_spec(committed => ensures end_committed_rule(staged, committed)))]
pub fn end_is_committed(staged: Option<Confirmed<()>>) -> bool {
    matches!(staged, Some(Confirmed::Applied(())))
}

/// Rule — The outbox is notified only of an end that is stored.
#[cfg_attr(verus_keep_ghost, verus_spec(notified => ensures end_notified_rule(ended, notified)))]
pub fn end_is_notified(ended: Confirmed<()>) -> bool {
    matches!(ended, Confirmed::Applied(()) | Confirmed::Replayed(()))
}

/// Rule — Only a cold Create fails the Workspace that it reserved. A prepared Create fails its children by its startup.
#[cfg_attr(verus_keep_ghost, verus_spec(fails => ensures reserved_workspace_rule(kind, fails)))]
pub fn fails_reserved_workspace(kind: MajorOpKind) -> bool {
    matches!(kind, MajorOpKind::ProvisionSandbox)
}

/// The child whose end is written with the parent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildEnd<S, W> {
    /// Fail Workspace, Worktree and Agent of this startup.
    Startup(S),
    /// Record the failed Workspace.
    Workspace(W),
    None,
}

/// Rule — A startup ends its own children. Without one, a failed Workspace leaves its event.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures child_end_rule(startup, workspace, end)))]
pub fn child_end<S, W>(startup: Option<S>, workspace: Option<W>) -> ChildEnd<S, W> {
    match (startup, workspace) {
        (Some(startup), _) => ChildEnd::Startup(startup),
        (None, Some(workspace)) => ChildEnd::Workspace(workspace),
        (None, None) => ChildEnd::None,
    }
}

/// The owners that the stored children of a prepared Create name.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupChildren<'a> {
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub agent_id: &'a str,
    pub workspace_id: &'a str,
    pub workspace_sandbox: &'a str,
    pub workspace_owner: &'a str,
    pub worktree_sandbox: &'a str,
    pub worktree_workspace: &'a str,
    pub worktree_owner: &'a str,
    pub worktree_agent: Option<&'a str>,
}

/// Rule — Workspace and Worktree belong to the parent, its owner and the starting Agent, and the stored Agent is the one of the startup.
/// Foreign children are refused before the stored Agent is read.
#[cfg_attr(verus_keep_ghost, verus_spec(own =>
    requires
        children_are_named(children) ==> stored_agent.requires(()) && one_late(stored_agent),
        forall|agent: A| children_are_named(children) && #[trigger] stored_agent.ensures((), Ok(agent))
            ==> same_agent.requires((&agent,)) && one_judgement(same_agent, &agent),
    ensures startup_children_rule(children, stored_agent, same_agent, own)
))]
pub fn startup_children_are_own<A, E>(
    children: StartupChildren<'_>,
    stored_agent: impl FnOnce() -> Result<A, E>,
    same_agent: impl FnOnce(&A) -> bool,
) -> Result<bool, E> {
    let named = match children.worktree_agent {
        Some(agent) => agent == children.agent_id,
        None => false,
    };
    if children.workspace_sandbox == children.sandbox_id
        && children.workspace_owner == children.owner
        && children.worktree_sandbox == children.sandbox_id
        && children.worktree_workspace == children.workspace_id
        && children.worktree_owner == children.owner
        && named
    {
        match stored_agent() {
            Ok(agent) => Ok(same_agent(&agent)),
            Err(error) => Err(error),
        }
    } else {
        Ok(false)
    }
}

/// Rule — Workspace and Worktree hold the same lease. A Worktree without one is not of this startup.
#[cfg_attr(verus_keep_ghost, verus_spec(shared =>
    requires worktree is Some ==> same.requires((worktree->0, workspace)) && one_comparison(same, worktree->0, workspace),
    ensures shared_lease_rule(workspace, worktree, same, shared)
))]
pub fn child_lease_is_shared<L>(
    workspace: &L,
    worktree: Option<&L>,
    same: impl FnOnce(&L, &L) -> bool,
) -> bool {
    match worktree {
        Some(worktree) => same(worktree, workspace),
        None => false,
    }
}

/// Rule — A child has failed with its parent only when its own guarded write applied.
#[cfg_attr(verus_keep_ghost, verus_spec(ended => ensures child_ended_rule(outcome, ended)))]
pub fn child_is_ended(outcome: TransitionOutcome) -> bool {
    matches!(outcome, TransitionOutcome::Applied)
}
