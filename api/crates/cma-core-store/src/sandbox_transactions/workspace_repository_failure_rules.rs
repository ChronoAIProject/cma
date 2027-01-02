//! Decide whether a failed first task may take its own Sandbox with it.

pub use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus};
use cma_sandbox_domain::OpExecPhase;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("workspace_repository_failure_rules_spec.rs");

/// How an operation was admitted. A replay keeps it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LifecycleBehavior {
    #[default]
    Legacy,
    PromptRepository,
    /// This admission cannot allocate before verifying the GitHub connection.
    ManagedRepository,
    /// Generic URL-only source admission. The durable pin chooses the source mode.
    RepositoryChoice,
    PublicRepository,
}

/// Rule — Every admission except the legacy one prepares its repository through a Profile.
#[cfg_attr(verus_keep_ghost, verus_spec(uses => ensures repository_profile_rule(behavior, uses)))]
pub fn uses_repository_profile(behavior: LifecycleBehavior) -> bool {
    matches!(
        behavior,
        LifecycleBehavior::PromptRepository
            | LifecycleBehavior::ManagedRepository
            | LifecycleBehavior::RepositoryChoice
            | LifecycleBehavior::PublicRepository
    )
}

/// The exact acknowledgement variants returned by the guarded failure write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepositoryPublicationOutcome {
    Applied,
    Superseded,
    StaleFence,
}

/// The bytes that every failure of a repository begins with: `repository_`.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const REPOSITORY_CLASS: [u8; 11] = [
    b'r', b'e', b'p', b'o', b's', b'i', b't', b'o', b'r', b'y', b'_',
];

/// Rule — A failure is one of the repository exactly when its class begins with `repository_`.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures repository_class_rule(class, named)))]
pub fn is_repository_failure(class: &str) -> bool {
    let bytes = class.as_bytes();
    let prefix = &REPOSITORY_CLASS;
    if bytes.len() < prefix.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix.len(), prefix.len() <= bytes.len(),
            bytes@ == class.spec_bytes(), prefix@ == REPOSITORY_CLASS@,
            forall |i: int| 0 <= i < index ==> bytes@[i] == #[trigger] prefix@[i],
        decreases prefix.len() - index
    ))]
    while index < prefix.len() {
        if bytes[index] != prefix[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(class.spec_bytes()[index as int] != REPOSITORY_CLASS@[index as int]);
            }
            return false;
        }
        index += 1;
    }
    true
}

/// The Workspace before and after its preparation failed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FailedPreparation<'a> {
    /// The class of the recorded failure.
    pub class: &'a str,
    pub before: WorkspaceStatus,
    pub is_initial: bool,
    pub was_ready: bool,
    pub profile_slot: Option<u16>,
    pub source: PreparedSource<'a>,
    pub after: WorkspaceStatus,
}

/// Rule — Only the failed first preparation of the first Profile Workspace, from a snapshot of its repository, may end the Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(initial => ensures initial_failure_rule(failed, initial)))]
pub fn initial_preparation_failed(failed: FailedPreparation<'_>) -> bool {
    is_repository_failure(failed.class)
        && matches!(failed.before, WorkspaceStatus::Preparing)
        && failed.is_initial
        && !failed.was_ready
        && matches!(failed.profile_slot, Some(0))
        && matches!(
            failed.source,
            PreparedSource::Public(_) | PreparedSource::Repository(_, _)
        )
        && matches!(failed.after, WorkspaceStatus::Failed)
}

/// The Sandbox as it is stored, beside the Workspace that failed in it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredAllocation<'a, R> {
    pub owner: &'a str,
    pub workspace_owner: &'a str,
    pub sandbox_id: &'a str,
    pub workspace_sandbox: &'a str,
    pub status: SandboxStatus,
    pub operation: Option<(MajorOpKind, OpExecPhase)>,
    pub provision_reserved: bool,
    pub runtime: Option<&'a R>,
    pub highest_generation: u64,
    pub key_generation: u64,
    pub workspace_profiles: usize,
}

/// The runtime that reported the failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FailedRuntime<'a, R> {
    pub binding: &'a R,
    pub bound_generation: Option<u64>,
    pub generation: u64,
    pub key_generation: u64,
}

/// Rule — The Sandbox still belongs to the failed Workspace alone: same owner, one Profile, no operation but its creation, and the exact runtime, generation and key that reported the failure.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged =>
    requires
        allocation_is_held(stored, failed) ==> same_runtime.requires((stored.runtime->0, failed.binding))
            && one_comparison(same_runtime, stored.runtime->0, failed.binding),
        asks_profile(stored, failed, same_runtime) ==> own_profile.requires(()) && one_late(own_profile),
    ensures allocation_unchanged_rule(stored, failed, same_runtime, own_profile, unchanged)
))]
pub fn allocation_is_unchanged<R>(
    stored: StoredAllocation<'_, R>,
    failed: FailedRuntime<'_, R>,
    same_runtime: impl FnOnce(&R, &R) -> bool,
    own_profile: impl FnOnce() -> bool,
) -> bool {
    let (Some(runtime), Some(bound)) = (stored.runtime, failed.bound_generation) else {
        return false;
    };
    let in_creation = match stored.operation {
        None => true,
        Some((kind, phase)) => {
            matches!(phase, OpExecPhase::Executing)
                && matches!(
                    kind,
                    MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox
                )
        }
    };
    stored.owner == stored.workspace_owner
        && stored.sandbox_id == stored.workspace_sandbox
        && matches!(
            stored.status,
            SandboxStatus::Provisioning | SandboxStatus::Active
        )
        && in_creation
        && !stored.provision_reserved
        && failed.generation > 0
        && bound == failed.generation
        && stored.highest_generation == failed.generation
        && stored.key_generation == failed.key_generation
        && stored.workspace_profiles == 1
        && same_runtime(runtime, failed.binding)
        && own_profile()
}

/// Rule — The operation names this Sandbox. When it names none yet, no other Sandbox may have its origin.
/// `other` says whether there is another one, and is missing when the origin cannot be looked up.
#[cfg_attr(verus_keep_ghost, verus_spec(original => ensures original_allocation_rule(recorded, sandbox_id, other, original)))]
pub fn is_original_allocation(
    recorded: Option<&str>,
    sandbox_id: &str,
    other: Option<bool>,
) -> bool {
    match recorded {
        Some(recorded) => recorded == sandbox_id,
        None => matches!(other, Some(false)),
    }
}

/// The pinned public source of a task.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PublicSource<'a> {
    pub url: &'a str,
    pub commit: &'a str,
}

/// The pinned connected source of a task.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ConnectedSource<'a> {
    pub owner: &'a str,
    pub repository: &'a str,
    /// The repository as the connection names it.
    pub connected: &'a str,
    pub commit: &'a str,
}

/// What the operation asked for and what it has pinned.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RepositoryTask<'a> {
    pub behavior: LifecycleBehavior,
    pub owner: &'a str,
    /// The request names an existing Sandbox.
    pub names_sandbox: bool,
    /// The request names an existing Workspace.
    pub names_workspace: bool,
    pub repository: Option<&'a str>,
    pub reference: Option<&'a str>,
    pub has_message: bool,
    pub public: Option<PublicSource<'a>>,
    pub connected: Option<ConnectedSource<'a>>,
    pub commit: Option<&'a str>,
}

/// The source that the failed Workspace was prepared from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PreparedSource<'a> {
    Public(PublicSource<'a>),
    Repository(&'a str, Option<&'a str>),
    Other,
}

/// Rule — The failed Workspace is the one that this operation created for its own repository: a public pin, a connected pin of its owner, or the requested repository, each at its exact commit.
#[cfg_attr(verus_keep_ghost, verus_spec(own =>
    requires asks_connection(task, source) ==> names_connected.requires(((prepared_repository(source)->0).0, task.connected->0.connected))
        && one_name(names_connected, (prepared_repository(source)->0).0, task.connected->0.connected),
    ensures task_source_rule(task, source, names_connected, own)
))]
pub fn task_prepared_source(
    task: RepositoryTask<'_>,
    source: PreparedSource<'_>,
    names_connected: impl FnOnce(&str, &str) -> bool,
) -> bool {
    let Some(repository) = task.repository else {
        return false;
    };
    if task.names_sandbox || task.names_workspace || !uses_repository_profile(task.behavior) {
        return false;
    }
    match (task.behavior, source) {
        (
            LifecycleBehavior::RepositoryChoice | LifecycleBehavior::PublicRepository,
            PreparedSource::Public(prepared),
        ) => match (task.public, task.connected, task.commit) {
            (Some(pin), None, None) => pin.url == prepared.url && pin.commit == prepared.commit,
            _ => false,
        },
        (LifecycleBehavior::RepositoryChoice, PreparedSource::Repository(url, reference)) => {
            match (task.public, task.connected, task.commit, reference) {
                (None, Some(pin), Some(commit), Some(reference)) => {
                    task.has_message
                        && pin.owner == task.owner
                        && repository == pin.repository
                        && reference == pin.commit
                        && commit == pin.commit
                        && names_connected(url, pin.connected)
                }
                _ => false,
            }
        }
        (
            LifecycleBehavior::PromptRepository | LifecycleBehavior::ManagedRepository,
            PreparedSource::Repository(url, reference),
        ) => {
            let asked = match task.commit {
                Some(commit) => Some(commit),
                None => task.reference,
            };
            let same = match (asked, reference) {
                (Some(asked), Some(reference)) => asked == reference,
                (None, None) => true,
                _ => false,
            };
            task.has_message && repository == url && same
        }
        _ => false,
    }
}

/// Rule — A Sandbox without an Agent is free only when the operation names no Agent and no Worktree is left.
/// `worktree` is read only when the operation names no Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(free => ensures unreserved_rule(agent_recorded, worktree, free)))]
pub fn hierarchy_is_unreserved(agent_recorded: bool, worktree: Option<bool>) -> bool {
    !agent_recorded && matches!(worktree, Some(false))
}

/// Rule — Only the running first start of an Agent may end with its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(starting => ensures running_start_rule(kind, phase, starting)))]
pub fn start_is_running(kind: MajorOpKind, phase: OpExecPhase) -> bool {
    matches!(kind, MajorOpKind::StartAgent) && matches!(phase, OpExecPhase::Executing)
}

/// The only Agent of the failed Workspace.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartingAgent<'a> {
    pub owner: &'a str,
    pub workspace_owner: &'a str,
    pub sandbox_id: &'a str,
    pub workspace_sandbox: &'a str,
    pub workspace_id: &'a str,
    pub failed_workspace: &'a str,
    pub origin_operation: Option<&'a str>,
    pub operation_id: &'a str,
    pub agent_id: &'a str,
    pub recorded_agent: Option<&'a str>,
    pub status: AgentStatus,
    pub stop_requested: bool,
    pub has_no_effects: bool,
}

/// Rule — The Agent belongs to the failed Workspace and its operation, is still starting and has left no effect in a runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures starting_agent_rule(agent, own)))]
pub fn starting_agent_is_own(agent: StartingAgent<'_>) -> bool {
    let created_here = match agent.origin_operation {
        Some(operation) => operation == agent.operation_id,
        None => false,
    };
    let recorded = match agent.recorded_agent {
        Some(recorded) => recorded == agent.agent_id,
        None => true,
    };
    agent.owner == agent.workspace_owner
        && agent.sandbox_id == agent.workspace_sandbox
        && agent.workspace_id == agent.failed_workspace
        && created_here
        && recorded
        && matches!(agent.status, AgentStatus::Starting)
        && !agent.stop_requested
        && agent.has_no_effects
}

/// What a first message is for. Older messages do not say it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessagePurpose {
    Setup,
    Task,
}

/// The first message of an Agent that has not started.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct QueuedMessage<'a> {
    pub state: FirstMessageDelivery,
    pub purpose: Option<MessagePurpose>,
    pub text: &'a str,
    pub attempt: u32,
    pub dispatch_generation: u64,
    pub was_fenced: bool,
}

/// Rule — The first message is the one that the operation asked for and was never sent. Without a task it is the setup message of a public repository.
#[cfg_attr(verus_keep_ghost, verus_spec(unsent => ensures unsent_message_rule(first, task, setup, is_public, unsent)))]
pub fn first_message_is_unsent(
    first: Option<QueuedMessage<'_>>,
    task: Option<&str>,
    setup: Option<&str>,
    is_public: bool,
) -> bool {
    let Some(first) = first else {
        return false;
    };
    let asked = match (task, setup) {
        (Some(task), _) => {
            matches!(first.purpose, Some(MessagePurpose::Task)) && first.text == task
        }
        (None, Some(setup)) => {
            is_public && matches!(first.purpose, Some(MessagePurpose::Setup)) && first.text == setup
        }
        (None, None) => false,
    };
    matches!(first.state, FirstMessageDelivery::Queued)
        && asked
        && first.attempt == 0
        && first.dispatch_generation == 0
        && !first.was_fenced
}

/// The Worktree of the Agent that ends with its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ChildWorktree<'a> {
    pub owner: &'a str,
    pub parent_owner: &'a str,
    pub sandbox_id: &'a str,
    pub parent_id: &'a str,
    pub workspace_id: &'a str,
    pub parent_workspace: &'a str,
    pub agent: Option<&'a str>,
    pub agent_id: &'a str,
    pub status: WorktreeStatus,
    pub base_commit: &'a str,
}

/// Rule — The Worktree of a starting Agent is its own, still being created and has no base commit.
#[cfg_attr(verus_keep_ghost, verus_spec(empty => ensures empty_worktree_rule(worktree, empty)))]
pub fn worktree_is_empty(worktree: ChildWorktree<'_>) -> bool {
    let named = match worktree.agent {
        Some(agent) => agent == worktree.agent_id,
        None => false,
    };
    worktree.owner == worktree.parent_owner
        && worktree.sandbox_id == worktree.parent_id
        && worktree.workspace_id == worktree.parent_workspace
        && named
        && matches!(worktree.status, WorktreeStatus::Creating)
        && worktree.base_commit.is_empty()
}

/// Rule — The Worktree of an Agent whose start has failed is its own and already removed.
#[cfg_attr(verus_keep_ghost, verus_spec(removed => ensures removed_worktree_rule(worktree, removed)))]
pub fn worktree_is_removed(worktree: ChildWorktree<'_>) -> bool {
    let named = match worktree.agent {
        Some(agent) => agent == worktree.agent_id,
        None => false,
    };
    worktree.owner == worktree.parent_owner
        && worktree.sandbox_id == worktree.parent_id
        && worktree.workspace_id == worktree.parent_workspace
        && named
        && matches!(worktree.status, WorktreeStatus::Removed)
}

/// Rule — A row that was read is written only when it is still exactly that one row.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures held_row_rule(matched, held)))]
pub fn row_is_held(matched: u64) -> bool {
    matched == 1
}

/// The operation whose first Agent has failed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FailedBootstrap<'a> {
    pub owner: &'a str,
    pub operation_owner: &'a str,
    /// The request names an existing Sandbox.
    pub names_sandbox: bool,
    /// The request names an existing Workspace.
    pub names_workspace: bool,
    pub sandbox_id: Option<&'a str>,
    pub agent_id: Option<&'a str>,
}

/// Rule — The operation belongs to this owner, created its own Sandbox and names both the Sandbox and the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(children => ensures bootstrap_children_rule(bootstrap, children)))]
pub fn bootstrap_children<'a>(bootstrap: FailedBootstrap<'a>) -> Option<(&'a str, &'a str)> {
    if bootstrap.operation_owner == bootstrap.owner
        && !bootstrap.names_sandbox
        && !bootstrap.names_workspace
    {
        match (bootstrap.sandbox_id, bootstrap.agent_id) {
            (Some(sandbox), Some(agent)) => Some((sandbox, agent)),
            _ => None,
        }
    } else {
        None
    }
}

/// The Agent whose first start has failed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FailedAgent<'a> {
    pub origin_operation: Option<&'a str>,
    pub operation_id: &'a str,
    pub owner: &'a str,
    pub operation_owner: &'a str,
    pub sandbox_id: &'a str,
    pub recorded_sandbox: Option<&'a str>,
    pub agent_id: &'a str,
    pub recorded_agent: Option<&'a str>,
    pub status: AgentStatus,
    pub has_failure: bool,
    pub was_ready: bool,
    pub has_generation: bool,
    pub has_conversation: bool,
    pub has_turn: bool,
    pub has_operation: bool,
    pub has_queue: bool,
}

/// The first message of an Agent whose start has failed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FailedMessage<'a> {
    pub state: FirstMessageDelivery,
    pub attempt: u32,
    pub is_valid: bool,
    pub code: Option<&'a str>,
}

/// Rule — The Agent of this operation failed before anything ran for it, and its first message failed with the start and was never sent.
#[cfg_attr(verus_keep_ghost, verus_spec(unsent => ensures failed_agent_rule(agent, first, unsent)))]
pub fn agent_failed_before_dispatch(
    agent: FailedAgent<'_>,
    first: Option<FailedMessage<'_>>,
) -> bool {
    let named = match (
        agent.origin_operation,
        agent.recorded_sandbox,
        agent.recorded_agent,
    ) {
        (Some(operation), Some(sandbox), Some(recorded)) => {
            operation == agent.operation_id
                && sandbox == agent.sandbox_id
                && recorded == agent.agent_id
        }
        _ => false,
    };
    let never_sent = match first {
        Some(first) => {
            matches!(first.state, FirstMessageDelivery::Failed)
                && first.attempt == 0
                && first.is_valid
                && match first.code {
                    Some(code) => code == "agent_startup_failed",
                    None => false,
                }
        }
        None => false,
    };
    named
        && agent.owner == agent.operation_owner
        && matches!(agent.status, AgentStatus::Failed)
        && agent.has_failure
        && !agent.was_ready
        && !agent.has_generation
        && !agent.has_conversation
        && !agent.has_turn
        && !agent.has_operation
        && !agent.has_queue
        && never_sent
}

/// The Sandbox whose first Agent has failed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BootstrapParent<'a> {
    pub origin_operation: Option<&'a str>,
    pub operation_id: &'a str,
    pub has_operation: bool,
    pub provision_reserved: bool,
    pub workspace_profiles: usize,
}

/// Rule — The operation created this Sandbox for one Workspace, and no other operation runs on it.
#[cfg_attr(verus_keep_ghost, verus_spec(idle => ensures idle_parent_rule(parent, idle)))]
pub fn bootstrap_parent_is_idle(parent: BootstrapParent<'_>) -> bool {
    let created_here = match parent.origin_operation {
        Some(operation) => operation == parent.operation_id,
        None => false,
    };
    created_here
        && !parent.has_operation
        && !parent.provision_reserved
        && parent.workspace_profiles == 1
}

/// Rule — The Workspace belongs to the owner of the Sandbox and to its first Profile.
#[cfg_attr(verus_keep_ghost, verus_spec(own =>
    requires owner@ == sandbox_owner@ && profile_slot == Some(0u16) ==> own_profile.requires(()) && one_late(own_profile),
    ensures own_workspace_rule(owner, sandbox_owner, profile_slot, own_profile, own)
))]
pub fn bootstrap_workspace_is_own(
    owner: &str,
    sandbox_owner: &str,
    profile_slot: Option<u16>,
    own_profile: impl FnOnce() -> bool,
) -> bool {
    owner == sandbox_owner && matches!(profile_slot, Some(0)) && own_profile()
}

/// What the retirement of the Sandbox answered.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealAnswer<'a> {
    Sealed,
    Replayed,
    /// Retired already, with the time of its purge.
    Retired(&'a str),
}

/// Rule — Only a new seal ends the task. A Sandbox that was sealed before belongs to another retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(new => ensures new_seal_rule(answer, new)))]
pub fn seal_is_new(answer: SealAnswer<'_>) -> bool {
    matches!(answer, SealAnswer::Sealed)
}

/// Rule — The failure of the operation is published only by its own guarded write.
#[cfg_attr(verus_keep_ghost, verus_spec(published => ensures published_failure_rule(outcome, published)))]
pub fn failure_is_published(outcome: RepositoryPublicationOutcome) -> bool {
    matches!(outcome, RepositoryPublicationOutcome::Applied)
}

/// Rule — A retired answer is confirmed only by a row with the same purge time. A seal names no time, and a row that has retired since confirms it too.
#[cfg_attr(verus_keep_ghost, verus_spec(purge_after => ensures confirming_purge_rule(answer, purge_after)))]
pub fn confirming_purge<'a>(answer: SealAnswer<'a>) -> Option<&'a str> {
    match answer {
        SealAnswer::Retired(purge_after) => Some(purge_after),
        SealAnswer::Sealed | SealAnswer::Replayed => None,
    }
}

/// What the stored Sandbox says about a seal whose commit was uncertain.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealReadback<'a> {
    /// The Sandbox has retired since, with the time of its purge.
    Retired(&'a str),
    /// The seal holds as it was answered.
    Unchanged,
    Corrupt,
}

/// Rule — The stored receipt is the answered one. A retired row says when it is purged, and a retired answer named the same time. A retiring row holds a seal only.
#[cfg_attr(verus_keep_ghost, verus_spec(readback =>
    requires same_receipt.requires((receipts.0, receipts.1)) && one_comparison(same_receipt, receipts.0, receipts.1),
    ensures seal_readback_rule(status, purge_after, answer, receipts, same_receipt, readback)
))]
pub fn seal_readback<'a, R>(
    status: SandboxStatus,
    purge_after: Option<&'a str>,
    answer: SealAnswer<'_>,
    receipts: (&R, &R),
    same_receipt: impl FnOnce(&R, &R) -> bool,
) -> SealReadback<'a> {
    if !same_receipt(receipts.0, receipts.1) {
        return SealReadback::Corrupt;
    }
    match (status, purge_after, answer) {
        (SandboxStatus::Retired, Some(stored), SealAnswer::Retired(answered)) => {
            if stored == answered {
                SealReadback::Retired(stored)
            } else {
                SealReadback::Corrupt
            }
        }
        (SandboxStatus::Retired, Some(stored), _) => SealReadback::Retired(stored),
        (SandboxStatus::Retiring, _, SealAnswer::Sealed | SealAnswer::Replayed) => {
            SealReadback::Unchanged
        }
        _ => SealReadback::Corrupt,
    }
}

/// Rule — A reviewed retirement is confirmed only by its own stored review. Every other retirement needs none.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    requires
        expected is Some ==> stored.requires(()) && one_late(stored),
        forall|review: R| expected is Some && #[trigger] stored.ensures((), Ok(Some(review)))
            ==> same.requires((&review, expected->0)) && one_comparison(same, &review, expected->0),
    ensures confirmed_review_rule(expected, stored, same, confirmed)
))]
pub fn review_is_confirmed<R, E>(
    expected: Option<&R>,
    stored: impl FnOnce() -> Result<Option<R>, E>,
    same: impl FnOnce(&R, &R) -> bool,
) -> Result<bool, E> {
    let Some(expected) = expected else {
        return Ok(true);
    };
    match stored() {
        Ok(Some(review)) => Ok(same(&review, expected)),
        Ok(None) => Ok(false),
        Err(error) => Err(error),
    }
}

/// The seven collections that can independently retain work for a Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtherAuthorityCollection {
    Workspaces,
    ProviderBindings,
    ResourceShares,
    SandboxSessions,
    AgentReuseBindings,
    WarmSandboxes,
    NativePrepared,
}

/// The exact fields of the Mongo query, on the caller's original collection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtherAuthorityFilter<'a> {
    OtherWorkspace {
        sandbox: &'a str,
        workspace: &'a str,
        sandbox_field: &'static str,
        id_field: &'static str,
    },
    BindingEither {
        sandbox: &'a str,
        nested_field: &'static str,
        legacy_field: &'static str,
    },
    Named {
        sandbox: &'a str,
        field: &'static str,
    },
}

// Rule — Other Workspaces exclude only the failed Workspace itself. A provider binding naming the Sandbox inside its record or beside it vetoes retirement. The three other Sandbox-id collections and two id collections use the corresponding stored keys.
#[cfg_attr(verus_keep_ghost, verus_spec(filter => ensures repository_authority_filter_result(collection, sandbox, workspace, filter)))]
pub fn repository_authority_filter<'a>(
    collection: OtherAuthorityCollection,
    sandbox: &'a str,
    workspace: &'a str,
) -> OtherAuthorityFilter<'a> {
    match collection {
        OtherAuthorityCollection::Workspaces => OtherAuthorityFilter::OtherWorkspace {
            sandbox,
            workspace,
            sandbox_field: "sandbox_id",
            id_field: "_id",
        },
        OtherAuthorityCollection::ProviderBindings => OtherAuthorityFilter::BindingEither {
            sandbox,
            nested_field: "record.sandbox_id",
            legacy_field: "sandbox_id",
        },
        OtherAuthorityCollection::ResourceShares
        | OtherAuthorityCollection::SandboxSessions
        | OtherAuthorityCollection::AgentReuseBindings => OtherAuthorityFilter::Named {
            sandbox,
            field: "sandbox_id",
        },
        OtherAuthorityCollection::WarmSandboxes | OtherAuthorityCollection::NativePrepared => {
            OtherAuthorityFilter::Named {
                sandbox,
                field: "_id",
            }
        }
    }
}

/// The next query, a definite veto or clearance, or the original read error.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OtherAuthorityNext<E> {
    Read(OtherAuthorityCollection),
    Veto,
    Clear,
    Failed(E),
}

// Rule — Only a successful empty read advances to the next collection. The first matching row vetoes retirement, the first driver error is returned unchanged, and clearance requires the last empty read after the preceding six.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures repository_authority_next_result(collection, observed, next)))]
pub fn repository_authority_next<T, E>(
    collection: OtherAuthorityCollection,
    observed: Result<Option<T>, E>,
) -> OtherAuthorityNext<E> {
    match observed {
        Err(error) => OtherAuthorityNext::Failed(error),
        Ok(Some(_)) => OtherAuthorityNext::Veto,
        Ok(None) => match collection {
            OtherAuthorityCollection::Workspaces => {
                OtherAuthorityNext::Read(OtherAuthorityCollection::ProviderBindings)
            }
            OtherAuthorityCollection::ProviderBindings => {
                OtherAuthorityNext::Read(OtherAuthorityCollection::ResourceShares)
            }
            OtherAuthorityCollection::ResourceShares => {
                OtherAuthorityNext::Read(OtherAuthorityCollection::SandboxSessions)
            }
            OtherAuthorityCollection::SandboxSessions => {
                OtherAuthorityNext::Read(OtherAuthorityCollection::AgentReuseBindings)
            }
            OtherAuthorityCollection::AgentReuseBindings => {
                OtherAuthorityNext::Read(OtherAuthorityCollection::WarmSandboxes)
            }
            OtherAuthorityCollection::WarmSandboxes => {
                OtherAuthorityNext::Read(OtherAuthorityCollection::NativePrepared)
            }
            OtherAuthorityCollection::NativePrepared => OtherAuthorityNext::Clear,
        },
    }
}

/// An observation in the exclusive failed bootstrap read sequence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExclusiveBootstrapObservation<'a, T, E, F> {
    OperationRead(Result<Option<T>, E>),
    Children(FailedBootstrap<'a>),
    AgentRead(Result<Option<T>, E>),
    Agent {
        agent: FailedAgent<'a>,
        first: Option<FailedMessage<'a>>,
    },
    ParentRead(Result<Option<T>, E>),
    Parent(BootstrapParent<'a>),
    WorkspaceRead(Result<Option<T>, E>),
    Workspace {
        owner: &'a str,
        sandbox_owner: &'a str,
        profile_slot: Option<u16>,
        own_profile: F,
    },
    OtherAuthority(Result<bool, E>),
    SiblingAgent(Result<Option<T>, E>),
    SiblingWorktree(Result<Option<T>, E>),
    WorktreeRead(Result<Option<T>, E>),
    Worktree(ChildWorktree<'a>),
}

/// Exactly one next read or qualified retirement, or the exact refusal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ExclusiveBootstrapNext<'a, T, E> {
    CheckOperation(T),
    ReadPurgedAgent { sandbox: &'a str, agent: &'a str },
    CheckAgent(T),
    ReadParent,
    CheckParent(T),
    ReadWorkspace,
    CheckWorkspace(T),
    ReadOtherAuthority,
    ReadSiblingAgent,
    ReadSiblingWorktree,
    ReadWorktree,
    CheckWorktree(T),
    Retire,
    Refuse,
    MissingOperation,
    Failed(E),
}

// Rule — Qualify the original operation, purged Agent, idle parent, own Workspace, every other authority, both sibling absences and the exact removed Worktree in order. The absent operation conflicts; other absence and any custody veto refuse; a reached read error retains its original value.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    requires exclusive_bootstrap_callback_bound(observed),
    ensures exclusive_bootstrap_next_result(observed, next)
))]
pub fn exclusive_bootstrap_next<'a, T, E, F: FnOnce() -> bool>(
    observed: ExclusiveBootstrapObservation<'a, T, E, F>,
) -> ExclusiveBootstrapNext<'a, T, E> {
    use ExclusiveBootstrapNext as Next;
    use ExclusiveBootstrapObservation as Observation;
    match observed {
        Observation::OperationRead(Ok(Some(row))) => Next::CheckOperation(row),
        Observation::OperationRead(Ok(None)) => Next::MissingOperation,
        Observation::Children(bootstrap) => match bootstrap_children(bootstrap) {
            Some((sandbox, agent)) => Next::ReadPurgedAgent { sandbox, agent },
            None => Next::Refuse,
        },
        Observation::AgentRead(Ok(Some(row))) => Next::CheckAgent(row),
        Observation::Agent { agent, first } => {
            if agent_failed_before_dispatch(agent, first) {
                Next::ReadParent
            } else {
                Next::Refuse
            }
        }
        Observation::ParentRead(Ok(Some(row))) => Next::CheckParent(row),
        Observation::Parent(parent) => {
            if bootstrap_parent_is_idle(parent) {
                Next::ReadWorkspace
            } else {
                Next::Refuse
            }
        }
        Observation::WorkspaceRead(Ok(Some(row))) => Next::CheckWorkspace(row),
        Observation::Workspace {
            owner,
            sandbox_owner,
            profile_slot,
            own_profile,
        } => {
            if bootstrap_workspace_is_own(owner, sandbox_owner, profile_slot, own_profile) {
                Next::ReadOtherAuthority
            } else {
                Next::Refuse
            }
        }
        Observation::OtherAuthority(Ok(false)) => Next::ReadSiblingAgent,
        Observation::SiblingAgent(Ok(None)) => Next::ReadSiblingWorktree,
        Observation::SiblingWorktree(Ok(None)) => Next::ReadWorktree,
        Observation::WorktreeRead(Ok(Some(row))) => Next::CheckWorktree(row),
        Observation::Worktree(worktree) => {
            if worktree_is_removed(worktree) {
                Next::Retire
            } else {
                Next::Refuse
            }
        }
        Observation::OperationRead(Err(error))
        | Observation::AgentRead(Err(error))
        | Observation::ParentRead(Err(error))
        | Observation::WorkspaceRead(Err(error))
        | Observation::OtherAuthority(Err(error))
        | Observation::SiblingAgent(Err(error))
        | Observation::SiblingWorktree(Err(error))
        | Observation::WorktreeRead(Err(error)) => Next::Failed(error),
        Observation::AgentRead(Ok(None))
        | Observation::ParentRead(Ok(None))
        | Observation::WorkspaceRead(Ok(None))
        | Observation::OtherAuthority(Ok(true))
        | Observation::SiblingAgent(Ok(Some(_)))
        | Observation::SiblingWorktree(Ok(Some(_)))
        | Observation::WorktreeRead(Ok(None)) => Next::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FailedMessageObservation<'a, E> {
    pub state: FirstMessageDelivery,
    pub attempt: u32,
    pub validation: Result<(), E>,
    pub code: Option<&'a str>,
}

/// Rule — An observed first message retains its exact delivery, attempt and failure code, and is valid only when its actual record validator succeeds. Absent messages remain absent.
#[cfg_attr(verus_keep_ghost, verus_spec(message => ensures repository_failed_message_rule(observed, message)))]
pub fn repository_failed_message<E>(
    observed: Option<FailedMessageObservation<'_, E>>,
) -> Option<FailedMessage<'_>> {
    match observed {
        Some(observed) => Some(FailedMessage {
            state: observed.state,
            attempt: observed.attempt,
            is_valid: matches!(observed.validation, Ok(_)),
            code: observed.code,
        }),
        None => None,
    }
}
