//! Startup custody and publication under the in-memory store mutex.
use super::super::startup_commands::{open, routed_epoch};
use super::*;
use crate::agent_ownership::PROTOCOL_VERSION;
use crate::sandbox::agent_io::AdmittedAgentCommand;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::store::AgentAdmission;
use crate::sandbox::store::{AgentStartupClaim, AgentStartupPublication, AgentStartupReady};
use crate::sandbox::{FirstMessageRecord, SandboxEventKind, WorktreeStatus};
use cma_operation_runner::fenced_timeout::start_agent_memory::{
    memory_ready_command_matches, memory_ready_event_matches, memory_ready_logs_match,
    memory_ready_read_step, memory_startup_claim_step, memory_startup_hierarchy_matches,
    MemoryReadyReadStep, MemoryStartupClaimFacts, MemoryStartupClaimStep, MemoryStartupSandbox,
    MemoryStartupWorkspace, MemoryStartupWorktree,
};
use cma_operation_runner::fenced_timeout::start_agent_rules::{
    memory_ready_log_index, memory_startup_checkout, memory_startup_due, memory_startup_lease,
    startup_published_identity_matches, MemoryStartupCandidate, MemoryStartupCheckout,
    MemoryStartupDue, MemoryStartupLease, StartupPublishedAgent, StartupPublishedIdentity,
};
use cma_sandbox_domain::lease::startup_claim_scope::{claim_scope_admits, ClaimScope};
use std::time::{SystemTime, UNIX_EPOCH};

mod interruption;
pub(in crate::sandbox::store::memory) mod observation;
mod offline_worktree;
mod parents;
pub(in crate::sandbox::store) use interruption::MemoryStartupInterruption;
pub(in crate::sandbox::store::memory) use offline_worktree::offline_worktree_materialization;
pub(in crate::sandbox::store::memory) use parents::current_hierarchy;

#[cfg(any(test, feature = "test-support"))]
impl InMemorySandboxStore {
    /// Inspect the stored StartAgent lease before its parents become claimable.
    pub fn startup_lease_for_test(&self, id: &AgentId) -> Option<ActiveOpLease> {
        self.lock().agent_startup.get(id)?.lease.clone()
    }
}

#[derive(Clone)]
pub(in crate::sandbox::store) struct MemoryAgentStartup {
    pub lease: Option<ActiveOpLease>,
    pub receiver_epoch: Option<u64>,
    pub open: Option<std::sync::Arc<open::StartupOpen>>,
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
    pub interruption: Option<MemoryStartupInterruption>,
}

#[derive(Clone)]
pub(in crate::sandbox::store) struct MemoryStartupPublication {
    lease: ActiveOpLease,
    proof: AgentStartupReady,
    home_identity: String,
    source_tree: Worktree,
    ready_tree: Worktree,
    logs: [AgentLogEntry; 2],
    event: SandboxEvent,
}

pub(super) fn is_due(state: &State, agent: &Agent, now: &str, now_ms: i64) -> bool {
    startup_due_row(state, agent, None, now, now_ms)
        && hierarchy(state, agent, WorktreeStatus::Creating).is_some()
}

// formal: core — Check the actual Agent and lease observations under the memory store lock. | cma_operation_runner::fenced_timeout::start_agent_rules::memory_startup_due
fn startup_due_row(
    state: &State,
    agent: &Agent,
    candidate: Option<&MemoryStartupCandidate<'_>>,
    now: &str,
    now_ms: i64,
) -> bool {
    let lease_until_ms = state
        .agent_startup
        .get(&agent.id)
        .and_then(|startup| startup.lease.as_ref())
        .map(|lease| lease.lease_until_ms);
    memory_startup_due(
        candidate,
        MemoryStartupDue {
            sandbox: agent.sandbox_id.as_str(),
            revision: agent.revision,
            status: agent.status,
            stop: agent.requested_stop_reason.as_ref(),
            ready_at: agent.work.ready_at.as_str(),
            lease_until_ms,
        },
        now,
        now_ms,
    )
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

// formal: no decision — Read and apply the journal and Worktree steps selected by cma_operation_runner::fenced_timeout::start_agent_memory::memory_startup_claim_step under the store lock.
pub(super) fn claim(
    state: &mut State,
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<AgentId>,
    now: SystemTime,
    retry_revision: Option<u64>,
) -> Result<Option<AgentStartupClaim>, SandboxStoreError> {
    let placement = ClaimScope {
        placed: scope.accepts(candidate),
        protocol: scope.protocol,
        member: scope.member_instance_id,
        local: None,
    };
    let placed = claim_scope_admits(&placement, PROTOCOL_VERSION, UNCLAIMED_STARTUP);
    let mut agent = None;
    let mut receiver = None;
    let mut due = None;
    let mut parents = None;
    let mut journal = None;
    let mut lease_choice = None;
    let mut built_lease = None;
    let mut checkout = None;
    let mut claim_time = None;
    let mut first_command = None;
    let mut first_command_hold = None;

    loop {
        match memory_startup_claim_step(MemoryStartupClaimFacts {
            placed,
            agent,
            receiver,
            due,
            parents,
            journal,
            lease_choice,
            built_lease: built_lease.as_ref().map(Option::as_ref),
            checkout,
        }) {
            MemoryStartupClaimStep::ReadAgent => {
                agent = Some(state.agents.get(&candidate.id));
            }
            MemoryStartupClaimStep::ReadReceiver(agent) => {
                receiver = Some(routed_epoch(&agent.id, scope.member_instance_id));
            }
            MemoryStartupClaimStep::ReadDue(agent, _) => {
                let now_ms = millis(now);
                claim_time = Some(now_ms);
                let candidate_scope = MemoryStartupCandidate {
                    sandbox: candidate.sandbox_id.as_str(),
                    retry_revision,
                };
                due = Some(startup_due_row(
                    state,
                    agent,
                    Some(&candidate_scope),
                    &crate::rfc3339_at(now),
                    now_ms,
                ));
            }
            MemoryStartupClaimStep::ReadParents(agent, _) => {
                parents = Some(hierarchy(state, agent, WorktreeStatus::Creating));
            }
            MemoryStartupClaimStep::ReadJournal(..) => {
                journal = Some(state.agent_startup.get(&candidate.id));
            }
            MemoryStartupClaimStep::SelectLease(_, epoch, (_, _, worktree), startup) => {
                lease_choice = Some(memory_startup_lease(
                    startup.lease.as_ref(),
                    startup.receiver_epoch,
                    epoch,
                    scope.member_instance_id,
                    UNCLAIMED_STARTUP,
                    &worktree.base_commit,
                ));
            }
            MemoryStartupClaimStep::BuildLease(choice) => {
                let now_ms = claim_time.expect("due work has a sampled clock");
                let lease = match choice {
                    MemoryStartupLease::Refuse => unreachable!("refused leases are not built"),
                    MemoryStartupLease::Assign {
                        previous,
                        retained_deadline,
                    } => ActiveOpLease::successor(
                        None,
                        previous.op_id.clone(),
                        previous.op_kind,
                        scope.member_instance_id.to_owned(),
                        now_ms,
                    )
                    .map(|mut lease| {
                        if let Some(deadline) = retained_deadline {
                            lease.deadline_at_ms = deadline;
                        }
                        lease
                    }),
                    MemoryStartupLease::Reacquire(previous) => previous.reacquire_expired(now_ms),
                    MemoryStartupLease::TakeOver(previous) => {
                        previous.take_over(scope.member_instance_id.to_owned(), now_ms)
                    }
                };
                built_lease = Some(lease);
            }
            MemoryStartupClaimStep::ReadCheckout => {
                let startup = journal
                    .flatten()
                    .expect("checkout follows the journal read");
                let first = startup.first_command.as_ref();
                first_command = first.map(|first| first.record.receipt.clone());
                first_command_hold = first.and_then(|first| first.hold.clone());
                let (_, workspace, worktree) = parents.flatten().expect("checkout has parents");
                let resolved_commit = workspace
                    .resolved_commit
                    .as_deref()
                    .expect("checked ready base");
                checkout = Some(memory_startup_checkout(
                    &worktree.base_commit,
                    worktree.revision,
                    resolved_commit,
                ));
            }
            MemoryStartupClaimStep::Write(lease, checkout) => {
                let lease = lease.clone();
                let (sandbox, workspace, worktree) =
                    parents.flatten().expect("a write has parents");
                let (sandbox, workspace, mut worktree) =
                    (sandbox.clone(), workspace.clone(), worktree.clone());
                let receiver_epoch = receiver
                    .flatten()
                    .expect("a write has a receiver observation");
                let mut agent = agent.flatten().expect("a write has an Agent").clone();
                if let MemoryStartupCheckout::Materialize { base, revision } = checkout {
                    worktree.base_commit = base.to_owned();
                    worktree.revision = revision;
                    state
                        .worktrees
                        .insert(worktree.id.clone(), worktree.clone());
                }
                let startup = state
                    .agent_startup
                    .get_mut(&candidate.id)
                    .expect("the journal remains locked");
                startup.lease = Some(lease.clone());
                startup.receiver_epoch = receiver_epoch;
                agent.hydrate_operation_lease(Some(lease.clone()));
                return Ok(Some(AgentStartupClaim {
                    lease,
                    receiver_epoch,
                    agent,
                    sandbox,
                    sandbox_fence: None,
                    workspace,
                    workspace_fence: None,
                    worktree,
                    first_command,
                    first_command_hold,
                    startup_open_payload: startup.open.as_ref().map(|pin| pin.payload.clone()),
                }));
            }
            MemoryStartupClaimStep::Decline => return Ok(None),
            MemoryStartupClaimStep::Conflict => return Err(SandboxStoreError::Conflict),
        }
    }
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
        || startup.receiver_epoch != claim.receiver_epoch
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
    if !open::valid_open(claim, proof) || crate::seconds_from_rfc3339(at).is_none() {
        return Err(SandboxStoreError::InvalidTransaction(
            "invalid Agent startup proof",
        ));
    }
    let matching_pin = startup
        .open
        .as_ref()
        .filter(|pin| pin.matches_ready(claim, proof));
    if let Some(prior) = &startup.publication {
        if &prior.proof != proof || prior.source_tree != claim.worktree {
            return Ok(Superseded);
        }
        return Ok(
            if matching_pin.is_some()
                && published_matches(state, claim, prior, startup.first_command.as_ref())
            {
                Replayed
            } else {
                Unresolved
            },
        );
    }
    let Some(pin) = matching_pin else {
        return Ok(Superseded);
    };
    let now = millis(SystemTime::now());
    if !startup.receiver_matches(claim)
        || !current_hierarchy(state, claim)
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
    if let Some(skills) = pin.resolved_skills() {
        next.work.resolved_skills = Some(skills.to_vec());
    }
    next.conversation.conversation_id = Some(proof.conversation_id.clone());
    next.conversation.runtime_generation = Some(proof.runtime_generation);
    next.transition(AgentStatus::Ready, at.to_owned(), None)
        .map_err(corrupt)?;
    next.work.settle(at.to_owned());
    next.hydrate_operation_fence(lease.op_fence);
    let open = crate::sandbox::agent_work::OriginalOpenReceipt::from_startup(
        lease.op_id.clone(),
        lease.originating_fence(),
        proof,
        at.to_owned(),
    )
    .ok_or(SandboxStoreError::Conflict)?;
    next.work.original_open = Some(open);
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
        home_identity: pin.home_identity().to_owned(),
        source_tree: claim.worktree.clone(),
        ready_tree: tree,
        logs,
        event,
    });
    candidate.agents.insert(next.id.clone(), next);
    *state = candidate;
    Ok(Committed)
}

// formal: no decision — Pass the indexed records to cma_operation_runner::fenced_timeout::start_agent_memory::memory_startup_hierarchy_matches.
pub(super) fn hierarchy<'a>(
    state: &'a State,
    agent: &Agent,
    status: WorktreeStatus,
) -> Option<(&'a Sandbox, &'a Workspace, &'a Worktree)> {
    let sandbox = state.sandboxes.get(&agent.sandbox_id)?;
    let workspace = state.workspaces.get(&agent.workspace_id)?;
    let worktree = state.worktrees.get(&agent.worktree_id)?;
    memory_startup_hierarchy_matches(
        agent.id.as_str(),
        agent.owner.as_str(),
        status,
        MemoryStartupSandbox {
            id: sandbox.id.as_str(),
            owner: sandbox.owner.as_str(),
            status: sandbox.status,
            runtime: sandbox.runtime.as_ref(),
        },
        MemoryStartupWorkspace {
            id: workspace.id.as_str(),
            owner: workspace.owner.as_str(),
            sandbox: workspace.sandbox_id.as_str(),
            status: workspace.status,
            commit: workspace.resolved_commit.as_deref(),
        },
        MemoryStartupWorktree {
            owner: worktree.owner.as_str(),
            sandbox: worktree.sandbox_id.as_str(),
            workspace: worktree.workspace_id.as_str(),
            agent: worktree.agent_id.as_ref().map(AgentId::as_str),
            status: worktree.status,
            base: &worktree.base_commit,
        },
    )
    .then_some((sandbox, workspace, worktree))
}

// formal: no decision — Read the locked records requested by cma_operation_runner::fenced_timeout::start_agent_memory::memory_ready_read_step and pass their exact comparisons back.
fn published_matches(
    state: &State,
    claim: &AgentStartupClaim,
    witness: &MemoryStartupPublication,
    command: Option<&MemoryStartupCommand>,
) -> bool {
    let proof = &witness.proof;
    let current = state.agents.get(&claim.agent.id);
    let exact = startup_published_identity_matches(
        current.map(|agent| StartupPublishedAgent {
            status: agent.status,
            created_at: &agent.created_at,
            owner: agent.owner.as_str(),
            worktree: agent.worktree_id.as_str(),
            conversation: agent.conversation.conversation_id.as_deref(),
            generation: agent.conversation.runtime_generation,
        }),
        StartupPublishedIdentity {
            created_at: &claim.agent.created_at,
            owner: claim.agent.owner.as_str(),
            worktree: claim.worktree.id.as_str(),
            conversation: &proof.conversation_id,
            generation: proof.runtime_generation,
        },
    );
    let (mut parents, mut logs, mut event, mut first_command) = (None, None, None, None);
    loop {
        match memory_ready_read_step(exact, parents, logs, event, first_command) {
            MemoryReadyReadStep::Parents => {
                let agent = current.expect("an exact published identity has an Agent");
                let hierarchy = hierarchy(state, agent, WorktreeStatus::Ready);
                parents = Some(parents::same_checkout(
                    hierarchy,
                    claim,
                    &witness.ready_tree,
                ));
            }
            MemoryReadyReadStep::Logs => {
                let agent = current.expect("an exact published identity has an Agent");
                let original = [&witness.logs[0], &witness.logs[1]];
                let observed = state.agent_logs.get(&agent.id).map(|log| {
                    let read = |entry: &AgentLogEntry| {
                        memory_ready_log_index(entry.seq, log.len())
                            .and_then(|index| log.get(index))
                    };
                    (read(original[0]), read(original[1]))
                });
                logs = Some(memory_ready_logs_match(original, observed, PartialEq::eq));
            }
            MemoryReadyReadStep::Event => {
                let agent = current.expect("an exact published identity has an Agent");
                let observed = state
                    .sandbox_events
                    .get(&agent.sandbox_id)
                    .map(Vec::as_slice);
                event = Some(memory_ready_event_matches(
                    &witness.event,
                    observed,
                    PartialEq::eq,
                ));
            }
            MemoryReadyReadStep::Command => {
                let command = command.map(|first| {
                    let expected = &first.record.receipt;
                    let observed = state
                        .agent_commands
                        .get(&expected.envelope.command_id)
                        .map(|live| &live.receipt);
                    (first.release_fence, expected, observed)
                });
                first_command = Some(memory_ready_command_matches(
                    claim.lease.op_fence,
                    command,
                    PartialEq::eq,
                ));
            }
            MemoryReadyReadStep::Answer(answer) => return answer,
        }
    }
}

pub(in crate::sandbox::store::memory) fn lease_matches(
    current: &ActiveOpLease,
    claimed: &ActiveOpLease,
) -> bool {
    current.phase == OpExecPhase::Executing && same_custody(current, claimed)
}

pub(super) fn same_custody(current: &ActiveOpLease, claimed: &ActiveOpLease) -> bool {
    current.op_id == claimed.op_id
        && current.op_kind == claimed.op_kind
        && current.op_fence == claimed.op_fence
        && current.owner_member == claimed.owner_member
        && current.phase == claimed.phase
        && current.effect_keys("") == claimed.effect_keys("")
        && current.deadline_at_ms == claimed.deadline_at_ms
}

pub(in crate::sandbox::store::memory) fn millis(now: SystemTime) -> i64 {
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
            receiver_epoch: None,
            open: None,
            first_command: None,
            publication: None,
        },
    );
    super::super::startup_commands::admit_first_command(state, admission, agent)
}
