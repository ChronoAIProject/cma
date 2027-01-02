//! Decisions over the Agent, parents and Worktree read under the memory store lock.

use super::start_agent_rules::{MemoryStartupCheckout, MemoryStartupLease};
use crate::ownership::OwnerIdentity;
use cma_sandbox_domain::lease::ActiveOpLease;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus, WorktreeStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("start_agent_memory_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryStartupSandbox<'a, Runtime> {
    pub id: &'a str,
    pub owner: &'a str,
    pub status: SandboxStatus,
    pub runtime: Option<Runtime>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryStartupWorkspace<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub status: WorkspaceStatus,
    pub commit: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryStartupWorktree<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub agent: Option<&'a str>,
    pub status: WorktreeStatus,
    pub base: &'a str,
}

/// Rule — Use the locked parent rows only when their states, owner and lineage still permit the requested checkout.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures memory_startup_hierarchy_result(agent, owner, status, sandbox, workspace, worktree, matches),
))]
pub fn memory_startup_hierarchy_matches<Runtime>(
    agent: &str,
    owner: &str,
    status: WorktreeStatus,
    sandbox: MemoryStartupSandbox<'_, Runtime>,
    workspace: MemoryStartupWorkspace<'_>,
    worktree: MemoryStartupWorktree<'_>,
) -> bool {
    matches!(sandbox.status, SandboxStatus::Active)
        && sandbox.runtime.is_some()
        && matches!(workspace.status, WorkspaceStatus::Ready)
        && worktree.status as u8 == status as u8
        && sandbox.owner == owner
        && workspace.owner == owner
        && worktree.owner == owner
        && workspace.sandbox == sandbox.id
        && worktree.sandbox == sandbox.id
        && worktree.workspace == workspace.id
        && matches!(worktree.agent, Some(bound) if bound == agent)
        && matches!(workspace.commit, Some(commit) if worktree.base.is_empty() || worktree.base == commit)
}

/// Selection around the original receiver liveness read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryStartupReceiver {
    Unowned,
    ReadCurrent,
    Current(u64),
    Refuse,
}

/// Rule — Only an exact Agent, member, protocol, and nonzero epoch authorize
/// reading liveness. An absent task owner records no receiver epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures memory_startup_receiver_result(agent, member, protocol, receiver, current, result),
))]
pub fn memory_startup_receiver(
    agent: &str,
    member: &str,
    protocol: u32,
    receiver: Option<OwnerIdentity<'_>>,
    current: Option<bool>,
) -> MemoryStartupReceiver {
    use MemoryStartupReceiver::*;
    let Some(owner) = receiver else {
        return Unowned;
    };
    if owner.agent_id != agent
        || owner.instance_id != member
        || owner.protocol != protocol
        || owner.epoch == 0
    {
        return Refuse;
    }
    match current {
        None => ReadCurrent,
        Some(true) => Current(owner.epoch),
        Some(false) => Refuse,
    }
}

/// The ordered policy after reading exact Agent identity and the locked records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryReadyReadStep {
    Parents,
    Logs,
    Event,
    Command,
    Answer(bool),
}

/// Rule — Replay checks parents, both exact logs, event, and optional first
/// command in that order, stopping at the first failed check.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures memory_ready_read_step_result(identity, parents, logs, event, command, step),
))]
pub fn memory_ready_read_step(
    identity: bool,
    parents: Option<bool>,
    logs: Option<bool>,
    event: Option<bool>,
    command: Option<bool>,
) -> MemoryReadyReadStep {
    use MemoryReadyReadStep::*;
    if !identity {
        return Answer(false);
    }
    match parents {
        None => return Parents,
        Some(false) => return Answer(false),
        Some(true) => {}
    }
    match logs {
        None => return Logs,
        Some(false) => return Answer(false),
        Some(true) => {}
    }
    match event {
        None => return Event,
        Some(false) => return Answer(false),
        Some(true) => {}
    }
    match command {
        None => Command,
        Some(answer) => Answer(answer),
    }
}

/// Rule — Both Ready log records must be present at their original one-based
/// positions, and each actual record must match the corresponding witness.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires memory_ready_log_comparable(original, observed, compare),
    ensures memory_ready_logs_result(original, observed, compare, matches),
))]
pub fn memory_ready_logs_match<'a, Log, Eq>(
    original: [&'a Log; 2],
    observed: Option<(Option<&'a Log>, Option<&'a Log>)>,
    compare: Eq,
) -> bool
where
    Eq: Fn(&'a Log, &'a Log) -> bool,
{
    matches!(observed, Some((Some(first), Some(second)))
        if compare(original[0], first) && compare(original[1], second))
}

/// Rule — An absent first command needs no replay write. A recorded one must
/// be released by this fence and equal the command at its original address.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires memory_ready_command_comparable(original, compare),
    ensures memory_ready_command_result(fence, original, compare, matches),
))]
pub fn memory_ready_command_matches<'a, Command, Eq>(
    fence: u64,
    original: Option<(Option<u64>, &'a Command, Option<&'a Command>)>,
    compare: Eq,
) -> bool
where
    Eq: FnOnce(&'a Command, &'a Command) -> bool,
{
    match original {
        None => true,
        Some((Some(release), original, Some(observed))) if release == fence => {
            compare(original, observed)
        }
        Some(_) => false,
    }
}

/// Rule — The locked Sandbox stream must contain the exact committed Ready event.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires memory_ready_event_comparable(original, observed, compare),
    ensures memory_ready_event_result(original, observed, compare, matches),
))]
pub fn memory_ready_event_matches<'a, Event, Eq>(
    original: &'a Event,
    observed: Option<&'a [Event]>,
    compare: Eq,
) -> bool
where
    Eq: Fn(&'a Event, &'a Event) -> bool,
{
    let Some(events) = observed else {
        return false;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= events.len(),
            observed == Some(events),
            forall |j: int| 0 <= j < index ==> #[trigger] compare.ensures((original, &events@[j]), false),
            memory_ready_event_comparable(original, Some(events), compare),
        decreases events.len() - index,
    ))]
    while index < events.len() {
        let matched = compare(original, &events[index]);
        if matched {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(compare.ensures((original, &events@[index as int]), matched));
                assert(exists |at: int| 0 <= at < events@.len()
                    && #[trigger] compare.ensures((original, &events@[at]), matched)) by {
                    assert(compare.ensures((original, &events@[index as int]), matched));
                }
                assert(memory_ready_event_result(original, Some(events), compare, matched));
            }
            return matched;
        }
        index += 1;
    }
    false
}

/// Rule — Memory custody has no persisted parent fences and carries the
/// complete claimed Agent, with its operation lease already hydrated.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires memory_ready_exact_record_comparable(claimed, observed, compare),
    ensures memory_startup_current_agent_result(claimed, observed, sandbox_fence, workspace_fence, compare, matches),
))]
pub fn memory_startup_current_agent_matches<'a, Agent, Eq>(
    claimed: &'a Agent,
    observed: Option<&'a Agent>,
    sandbox_fence: Option<u64>,
    workspace_fence: Option<u64>,
    compare: Eq,
) -> bool
where
    Eq: FnOnce(&'a Agent, &'a Agent) -> bool,
{
    matches!(observed, Some(observed) if compare(claimed, observed))
        && sandbox_fence.is_none()
        && workspace_fence.is_none()
}

/// The next observation or exact write under the memory claim lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryStartupClaimStep<'a, Agent, Parents, Journal> {
    ReadAgent,
    ReadReceiver(Agent),
    ReadDue(Agent, Option<u64>),
    ReadParents(Agent, Option<u64>),
    ReadJournal(Agent, Option<u64>, Parents),
    SelectLease(Agent, Option<u64>, Parents, Journal),
    BuildLease(MemoryStartupLease<'a>),
    ReadCheckout,
    Write(&'a ActiveOpLease, MemoryStartupCheckout<'a>),
    Decline,
    Conflict,
}

/// Observations collected in order while the memory claim lock is held.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryStartupClaimFacts<'a, Agent, Parents, Journal> {
    pub placed: bool,
    pub agent: Option<Option<Agent>>,
    pub receiver: Option<Option<Option<u64>>>,
    pub due: Option<bool>,
    pub parents: Option<Option<Parents>>,
    pub journal: Option<Option<Journal>>,
    pub lease_choice: Option<MemoryStartupLease<'a>>,
    pub built_lease: Option<Option<&'a ActiveOpLease>>,
    pub checkout: Option<MemoryStartupCheckout<'a>>,
}

/// Rule — Follow the original claim order. Only an admitted lease and a
/// completed checkout choice may reach the write under the memory lock.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures memory_startup_claim_step_result(facts, step)))]
pub fn memory_startup_claim_step<Agent: Copy, Parents: Copy, Journal: Copy>(
    facts: MemoryStartupClaimFacts<'_, Agent, Parents, Journal>,
) -> MemoryStartupClaimStep<'_, Agent, Parents, Journal> {
    use MemoryStartupClaimStep::*;
    if !facts.placed {
        return Decline;
    }
    let agent = match facts.agent {
        None => return ReadAgent,
        Some(None) => return Decline,
        Some(Some(agent)) => agent,
    };
    let receiver = match facts.receiver {
        None => return ReadReceiver(agent),
        Some(None) => return Decline,
        Some(Some(receiver)) => receiver,
    };
    match facts.due {
        None => return ReadDue(agent, receiver),
        Some(false) => return Decline,
        Some(true) => {}
    }
    let parents = match facts.parents {
        None => return ReadParents(agent, receiver),
        Some(None) => return Decline,
        Some(Some(parents)) => parents,
    };
    let journal = match facts.journal {
        None => return ReadJournal(agent, receiver, parents),
        Some(None) => return Decline,
        Some(Some(journal)) => journal,
    };
    let choice = match facts.lease_choice {
        None => return SelectLease(agent, receiver, parents, journal),
        Some(MemoryStartupLease::Refuse) => return Decline,
        Some(choice) => choice,
    };
    let lease = match facts.built_lease {
        None => return BuildLease(choice),
        Some(None) => return Conflict,
        Some(Some(lease)) => lease,
    };
    match facts.checkout {
        None => ReadCheckout,
        Some(MemoryStartupCheckout::Exhausted) => Conflict,
        Some(checkout) => Write(lease, checkout),
    }
}
