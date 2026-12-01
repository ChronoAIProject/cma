//! Startup custody and publication under the in-memory store mutex.
use super::*;
use crate::agent_ownership::PROTOCOL_VERSION;
use crate::sandbox::agent_capacity_recovery::state::OriginalOpenReceipt;
use crate::sandbox::agent_io::AdmittedAgentCommand;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::store::AgentAdmission;
use crate::sandbox::store::{AgentStartupClaim, AgentStartupPublication, AgentStartupReady};
use crate::sandbox::FirstMessageRecord;
use crate::sandbox::{SandboxEventKind, WorktreeStatus};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub(in crate::sandbox::store) struct MemoryAgentStartup {
    pub lease: Option<ActiveOpLease>,
    pub first_command: Option<MemoryStartupCommand>,
    pub publication: Option<MemoryStartupPublication>,
}

#[derive(Clone)]
pub(in crate::sandbox::store) struct MemoryStartupCommand {
    pub admission_key: String,
    pub input: FirstMessageRecord,
    pub record: AdmittedAgentCommand,
    pub hold: Option<String>,
    pub release_fence: Option<u64>,
}

#[derive(Clone)]
pub(in crate::sandbox::store) struct MemoryStartupPublication {
    lease: ActiveOpLease,
    proof: AgentStartupReady,
    source_tree: Worktree,
    ready_tree: Worktree,
    logs: [AgentLogEntry; 2],
    event: SandboxEvent,
}

pub(super) fn is_due(state: &State, agent: &Agent, now: &str, now_ms: i64) -> bool {
    agent.status == AgentStatus::Starting
        && agent.requested_stop_reason.is_none()
        && agent.work.ready_at.as_str() <= now
        && state
            .agent_startup
            .get(&agent.id)
            .and_then(|startup| startup.lease.as_ref())
            .is_some_and(|lease| lease.lease_until_ms <= now_ms)
        && hierarchy(state, agent, WorktreeStatus::Creating).is_some()
}

pub(super) fn includes(state: &State, agent: &Agent, filter: AgentWorkDiscovery<'_>) -> bool {
    use crate::sandbox::store::StartupWorkFilter;
    let unclaimed = state.agent_startup[&agent.id]
        .lease
        .as_ref()
        .is_some_and(|lease| lease.owner_member == UNCLAIMED_STARTUP);
    let included = match filter.startup {
        StartupWorkFilter::All => true,
        StartupWorkFilter::Exclude(ids) => !unclaimed || !ids.contains(&agent.sandbox_id),
        StartupWorkFilter::Probe(id) => unclaimed && id == &agent.sandbox_id,
    };
    included
        && (!unclaimed
            || !(filter.receiver_holds.contains(&agent.id)
                || filter
                    .acquisition_cooldowns
                    .and_then(|items| items.get(&agent.id))
                    .is_some_and(|work| {
                        work.control_revision == Some(agent.revision)
                            && work.ready_at == agent.work.ready_at
                    })))
}

pub(super) fn claim(
    state: &mut State,
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<AgentId>,
    now: SystemTime,
    retry_revision: Option<u64>,
) -> Result<Option<AgentStartupClaim>, SandboxStoreError> {
    if !scope.accepts(candidate)
        || scope.protocol != PROTOCOL_VERSION
        || scope.member_instance_id.is_empty()
        || scope.member_instance_id == UNCLAIMED_STARTUP
    {
        return Ok(None);
    }
    let Some(agent) = state.agents.get(&candidate.id) else {
        return Ok(None);
    };
    let now_ms = millis(now);
    if agent.sandbox_id != candidate.sandbox_id
        || retry_revision.is_some_and(|revision| revision != agent.revision)
        || !is_due(state, agent, &crate::rfc3339_at(now), now_ms)
    {
        return Ok(None);
    }
    let Some((sandbox, workspace, worktree)) = hierarchy(state, agent, WorktreeStatus::Creating)
    else {
        return Ok(None);
    };
    let (sandbox, workspace, mut worktree) = (sandbox.clone(), workspace.clone(), worktree.clone());
    let Some(startup) = state.agent_startup.get_mut(&candidate.id) else {
        return Ok(None);
    };
    let Some(previous) = &startup.lease else {
        return Ok(None);
    };
    let lease = if previous.owner_member == UNCLAIMED_STARTUP {
        ActiveOpLease::successor(
            None,
            previous.op_id.clone(),
            previous.op_kind,
            scope.member_instance_id.to_owned(),
            now_ms,
        )
        .map(|mut lease| {
            lease.deadline_at_ms = previous.deadline_at_ms;
            lease
        })
    } else if previous.owner_member == scope.member_instance_id {
        previous.reacquire_expired(now_ms)
    } else {
        previous.take_over(scope.member_instance_id.to_owned(), now_ms)
    }
    .ok_or(SandboxStoreError::Conflict)?;
    let first_command = startup
        .first_command
        .as_ref()
        .map(|first| first.record.receipt.clone());
    let first_command_hold = startup
        .first_command
        .as_ref()
        .and_then(|first| first.hold.clone());
    if worktree.base_commit.is_empty() {
        worktree.base_commit.clone_from(
            workspace
                .resolved_commit
                .as_ref()
                .expect("checked ready base"),
        );
        worktree.revision = worktree
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        state
            .worktrees
            .insert(worktree.id.clone(), worktree.clone());
    }
    startup.lease = Some(lease.clone());
    Ok(Some(AgentStartupClaim {
        lease,
        receiver_epoch: None,
        agent: agent.clone(),
        sandbox,
        sandbox_fence: None,
        workspace,
        workspace_fence: None,
        worktree,
        first_command,
        first_command_hold,
    }))
}

pub(super) fn publish(
    state: &mut State,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    at: &str,
) -> Result<AgentStartupPublication, SandboxStoreError> {
    use AgentStartupPublication::{Committed, Replayed, StaleFence, Superseded, Unresolved};
    let Some(startup) = state.agent_startup.get(&claim.agent.id) else {
        return Ok(Superseded);
    };
    let authority = startup
        .lease
        .as_ref()
        .or_else(|| startup.publication.as_ref().map(|witness| &witness.lease));
    let Some(lease) = authority else {
        return Ok(Superseded);
    };
    if lease.op_fence > claim.lease.op_fence {
        return Ok(StaleFence);
    }
    if !lease_matches(lease, &claim.lease)
        || claim.receiver_epoch.is_some()
        || startup
            .first_command
            .as_ref()
            .and_then(|first| first.hold.as_ref())
            != claim.first_command_hold.as_ref()
        || startup
            .first_command
            .as_ref()
            .map(|first| &first.record.receipt)
            != claim.first_command.as_ref()
    {
        return Ok(Superseded);
    }
    if !valid_open(claim, proof) || crate::seconds_from_rfc3339(at).is_none() {
        return Err(SandboxStoreError::InvalidTransaction(
            "invalid Agent startup proof",
        ));
    }
    if let Some(prior) = &startup.publication {
        if &prior.proof != proof || prior.source_tree != claim.worktree {
            return Ok(Superseded);
        }
        return Ok(
            if published_matches(state, claim, prior, startup.first_command.as_ref()) {
                Replayed
            } else {
                Unresolved
            },
        );
    }
    let now = millis(SystemTime::now());
    if !current_hierarchy(state, claim)
        || lease.lease_until_ms <= now
        || lease.deadline_at_ms <= now
    {
        return Ok(Superseded);
    }
    let log = state
        .agent_logs
        .get(&claim.agent.id)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    if u64::try_from(log.len()).ok() != Some(claim.agent.conversation.last_seq)
        || log.last().map(|entry| entry.seq) != Some(claim.agent.conversation.last_seq)
    {
        return Err(SandboxStoreError::SequenceConflict);
    }
    let mut candidate = state.clone();
    let mut next = claim.agent.clone();
    if next
        .conversation
        .first_message
        .as_ref()
        .is_some_and(|first| first.common_binding.is_none())
    {
        next.conversation.first_message = None;
    }
    next.conversation.conversation_id = Some(proof.conversation_id.clone());
    next.conversation.runtime_generation = Some(proof.runtime_generation);
    next.transition(AgentStatus::Ready, at.to_owned(), None)
        .map_err(corrupt)?;
    next.work.settle(at.to_owned());
    next.hydrate_operation_fence(claim.lease.op_fence);
    next.work.original_open = Some(
        OriginalOpenReceipt::from_startup(
            claim.lease.op_id.clone(),
            claim.lease.originating_fence(),
            proof,
            at.to_owned(),
        )
        .ok_or(SandboxStoreError::InvalidTransaction(
            "invalid original Agent Open receipt",
        ))?,
    );
    next.conversation.last_seq = next
        .conversation
        .last_seq
        .checked_add(2)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    next.validate_conversation().map_err(corrupt)?;
    let mut tree = claim.worktree.clone();
    tree.branch.clone_from(&proof.worktree_branch);
    tree.base_commit.clone_from(&proof.worktree_base_commit);
    tree.transition(WorktreeStatus::Ready).map_err(corrupt)?;
    let mut command = startup.first_command.clone();
    if let Some(first) = &mut command {
        let id = &first.record.receipt.envelope.command_id;
        let key = (first.record.scope(), first.record.key_sha256.clone());
        if first.release_fence.is_some()
            || candidate.agent_command_keys.get(&key) != Some(id)
            || candidate.agent_commands.get(id) != Some(&first.record)
        {
            return Ok(Superseded);
        }
        first.release_fence = Some(claim.lease.op_fence);
    }
    let kinds = [
        AgentLogKind::ConversationOpened {
            conversation_id: proof.conversation_id.clone(),
            runtime_generation: proof.runtime_generation,
        },
        AgentLogKind::StatusChanged {
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        },
    ];
    let logs = std::array::from_fn(|index| AgentLogEntry {
        agent_id: next.id.clone(),
        seq: next.conversation.last_seq - 1 + index as u64,
        appended_at: at.to_owned(),
        kind: kinds[index].clone(),
    });
    candidate
        .agent_logs
        .get_mut(&next.id)
        .ok_or(SandboxStoreError::SequenceConflict)?
        .extend_from_slice(&logs);
    let event = append_sandbox_event(
        &mut candidate,
        &next.sandbox_id,
        at.to_owned(),
        SandboxEventKind::AgentStatusChanged {
            agent_id: next.id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        },
    )?;
    candidate.worktrees.insert(tree.id.clone(), tree.clone());
    let settled = candidate
        .agent_startup
        .get_mut(&next.id)
        .expect("copied startup");
    settled.lease = None;
    settled.first_command = command;
    settled.publication = Some(MemoryStartupPublication {
        lease: lease.clone(),
        proof: proof.clone(),
        source_tree: claim.worktree.clone(),
        ready_tree: tree,
        logs,
        event,
    });
    candidate.agents.insert(next.id.clone(), next);
    *state = candidate;
    Ok(Committed)
}

fn hierarchy<'a>(
    state: &'a State,
    agent: &Agent,
    status: WorktreeStatus,
) -> Option<(&'a Sandbox, &'a Workspace, &'a Worktree)> {
    let sandbox = state.sandboxes.get(&agent.sandbox_id)?;
    let workspace = state.workspaces.get(&agent.workspace_id)?;
    let worktree = state.worktrees.get(&agent.worktree_id)?;
    (sandbox.status == SandboxStatus::Active
        && sandbox.runtime.is_some()
        && workspace.status == WorkspaceStatus::Ready
        && worktree.status == status
        && sandbox.owner == agent.owner
        && workspace.owner == agent.owner
        && worktree.owner == agent.owner
        && workspace.sandbox_id == sandbox.id
        && worktree.sandbox_id == sandbox.id
        && worktree.workspace_id == workspace.id
        && worktree.agent_id.as_ref() == Some(&agent.id)
        && workspace
            .resolved_commit
            .as_ref()
            .is_some_and(|base| worktree.base_commit.is_empty() || &worktree.base_commit == base))
    .then_some((sandbox, workspace, worktree))
}

pub(super) fn current_hierarchy(state: &State, claim: &AgentStartupClaim) -> bool {
    state.agents.get(&claim.agent.id) == Some(&claim.agent)
        && claim.sandbox_fence.is_none()
        && claim.workspace_fence.is_none()
        && hierarchy(state, &claim.agent, WorktreeStatus::Creating).is_some_and(
            |(sandbox, workspace, worktree)| {
                same_parents(sandbox, workspace, claim) && worktree == &claim.worktree
            },
        )
}

fn same_parents(sandbox: &Sandbox, workspace: &Workspace, claim: &AgentStartupClaim) -> bool {
    sandbox.id == claim.sandbox.id
        && sandbox.created_at == claim.sandbox.created_at
        && sandbox.runtime.is_some()
        && sandbox.runtime == claim.sandbox.runtime
        && sandbox.lifecycle.runtime_generation_high_water
            == claim.sandbox.lifecycle.runtime_generation_high_water
        && workspace.id == claim.workspace.id
        && workspace.created_at == claim.workspace.created_at
        && workspace.resolved_commit == claim.workspace.resolved_commit
}

fn published_matches(
    state: &State,
    claim: &AgentStartupClaim,
    witness: &MemoryStartupPublication,
    command: Option<&MemoryStartupCommand>,
) -> bool {
    let proof = &witness.proof;
    let Some(agent) = state.agents.get(&claim.agent.id) else {
        return false;
    };
    matches!(
        agent.status,
        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
    ) && agent.created_at == claim.agent.created_at
        && agent.owner == claim.agent.owner
        && agent.worktree_id == claim.worktree.id
        && agent.conversation.conversation_id.as_ref() == Some(&proof.conversation_id)
        && agent.conversation.runtime_generation == Some(proof.runtime_generation)
        && hierarchy(state, agent, WorktreeStatus::Ready).is_some_and(
            |(sandbox, workspace, tree)| {
                same_parents(sandbox, workspace, claim) && tree == &witness.ready_tree
            },
        )
        && state.agent_logs.get(&agent.id).is_some_and(|log| {
            witness.logs.iter().all(|entry| {
                usize::try_from(entry.seq - 1)
                    .ok()
                    .and_then(|index| log.get(index))
                    == Some(entry)
            })
        })
        && state
            .sandbox_events
            .get(&agent.sandbox_id)
            .is_some_and(|events| events.contains(&witness.event))
        && command.is_none_or(|first| {
            first.release_fence == Some(claim.lease.op_fence)
                && state
                    .agent_commands
                    .get(&first.record.receipt.envelope.command_id)
                    .is_some_and(|live| live.receipt == first.record.receipt)
        })
}

fn valid_open(claim: &AgentStartupClaim, proof: &AgentStartupReady) -> bool {
    let key = claim
        .lease
        .effect_keys(claim.agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    proof.agent_id == claim.agent.id
        && proof.effect_key == key.as_str()
        && proof.open_request_sha256.len() == 64
        && proof
            .open_request_sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && proof.authority_fence == claim.lease.op_fence
        && claim
            .agent
            .conversation
            .runtime_generation
            .unwrap_or_default()
            .checked_add(1)
            == Some(proof.runtime_generation)
        && !proof.conversation_id.is_empty()
        && proof.conversation_id.len() <= 512
        && proof.conversation_id.trim() == proof.conversation_id
        && !proof.conversation_id.chars().any(char::is_control)
        && proof.worktree_path == claim.worktree.path
        && proof.worktree_branch == format!("cma/{}-{key}", claim.worktree.name)
        && claim.workspace.resolved_commit.as_ref() == Some(&proof.worktree_base_commit)
}

pub(super) fn lease_matches(current: &ActiveOpLease, claimed: &ActiveOpLease) -> bool {
    current.op_id == claimed.op_id
        && current.op_kind == claimed.op_kind
        && current.op_fence == claimed.op_fence
        && current.owner_member == claimed.owner_member
        && current.phase == OpExecPhase::Executing
        && current.phase == claimed.phase
        && current.effect_keys("") == claimed.effect_keys("")
        && current.deadline_at_ms == claimed.deadline_at_ms
}

pub(super) fn millis(now: SystemTime) -> i64 {
    now.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or_default()
}

fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

pub(super) const UNCLAIMED_STARTUP: &str = "unclaimed";

pub(in crate::sandbox::store::memory) fn stage_startup(
    state: &mut State,
    admission: &AgentAdmission,
    agent: &Agent,
) -> Result<(), SandboxStoreError> {
    let operation_id = super::super::startup_commands::startup_operation_id(admission);
    let now_ms = millis(SystemTime::now());
    let mut lease = ActiveOpLease::successor(
        None,
        operation_id,
        MajorOpKind::StartAgent,
        UNCLAIMED_STARTUP.to_owned(),
        now_ms,
    )
    .ok_or(SandboxStoreError::Conflict)?;
    lease.lease_until_ms = now_ms;
    state.agent_startup.insert(
        agent.id.clone(),
        MemoryAgentStartup {
            lease: Some(lease),
            first_command: None,
            publication: None,
        },
    );
    super::super::startup_commands::admit_first_command(state, admission, agent)
}
