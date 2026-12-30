//! Own the Prepared hierarchy and its original startup command under one lock.

use cma_operation_runner::fenced_timeout::{
    create_prepared_rules::prepared_only_child, OperationContext, RollbackCause,
};

use super::super::{
    create_publication_rules::{
        prepared_admission_lineage, prepared_command_revision, prepared_stage_inputs,
        PreparedChildIdentity, PreparedCommandWork,
    },
    initial_prepared_create_context, prepared_workspace_predecessor,
};
use super::agent_lifecycle::startup::{stage_startup, MemoryStartupCommand};
use super::*;
use crate::profiles::{content_digest, WorkspaceLocation};
use crate::sandbox::agent_io::{AdmissionReceipt, AdmittedAgentCommand, CommandWorkState};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::{
    AgentOrigin, SandboxOrigin, WarmSandbox, WarmSandboxState, WorkspaceOrigin, WorkspaceSource,
    WorkspaceStatus, WorkspaceWorkState,
};

mod custody;
mod rollback;
mod terminal;

type PreparedTerminal = super::super::create_publication_rules::PreparedTerminal<
    crate::sandbox::SandboxCredentialAuthority,
    Box<layer3_adapter::wire::v4::PrepareAgentResourcesResponse>,
    Box<layer3_adapter::HomeVolumeAttachment>,
>;

#[derive(Clone)]
pub(in crate::sandbox::store) struct MemoryPreparation {
    reservation: WarmSandbox,
    warm_receiver_fence: Option<u64>,
    lineage: Option<PreparedLineage>,
}

#[derive(Clone)]
struct PreparedLineage {
    context: OperationContext,
    parent: Sandbox,
    cause: Option<RollbackCause>,
    workspace: WorkspaceId,
    worktree: WorktreeId,
    agent: AgentId,
    first_command: Option<AdmissionReceipt>,
    agent_input_fingerprint: String,
    input_purpose: Option<crate::sandbox::FirstMessagePurpose>,
    original_workspace: Workspace,
    original_worktree: Worktree,
    original_agent: Agent,
    original_agent_lease: ActiveOpLease,
    terminal: Option<PreparedTerminal>,
    cleanup: Option<layer3_adapter::agent_sandbox::NativePoolCleanup>,
}

pub(super) struct PreparedAdmission<'a> {
    reservation: &'a SandboxId,
    expected_revision: u64,
    runtime_version: &'a str,
    agent: AgentAdmission,
    member: &'a str,
}

pub(super) struct ClaimedPreparation {
    reservation: WarmSandbox,
    warm_receiver_fence: Option<u64>,
    context: OperationContext,
    agent: AgentAdmission,
}

impl MemoryPreparation {
    pub(super) fn owns_workspace(&self, workspace: &WorkspaceId) -> bool {
        self.lineage
            .as_ref()
            .is_some_and(|lineage| &lineage.workspace == workspace && lineage.terminal.is_none())
    }
}

impl InMemorySandboxStore {
    /// Retain the warm pool's ready row with its receiver fence.
    // formal: open — Verify the Ready row and retain its receiver fence in the reservation slot.
    pub fn register_ready_preparation(
        &self,
        reservation: WarmSandbox,
        warm_receiver_fence: Option<u64>,
    ) -> Result<(), SandboxStoreError> {
        reservation.validate()?;
        if reservation.state != WarmSandboxState::Ready {
            return Err(SandboxStoreError::Conflict);
        }
        let mut state = self.lock();
        let id = reservation.id.clone();
        if state.sandboxes.contains_key(&id) || state.prepared_creates.contains_key(&id) {
            return Err(SandboxStoreError::Duplicate);
        }
        state.prepared_creates.insert(
            id,
            MemoryPreparation {
                reservation,
                warm_receiver_fence,
                lineage: None,
            },
        );
        Ok(())
    }

    /// Claim the observed Ready reservation and admit its original child rows
    /// and first command atomically with the owned Sandbox.
    // formal: open — Bind the unbound lifecycle request to its existing quota and replay write.
    pub fn admit_prepared_sandbox(
        &self,
        admission: SandboxAdmission,
        reservation: &SandboxId,
        expected_revision: u64,
        runtime_version: &str,
        agent: AgentAdmission,
        member: &str,
    ) -> Result<SandboxAdmissionResult, SandboxStoreError> {
        if admission.binding.is_some() || agent.binding.is_some() {
            return Err(SandboxStoreError::Conflict);
        }
        self.admit_sandbox_candidate(
            admission,
            Some(PreparedAdmission {
                reservation,
                expected_revision,
                runtime_version,
                agent,
                member,
            }),
        )
    }
}

impl PreparedAdmission<'_> {
    // formal: open — Reconcile only the original reservation, Agent input and child identities.
    pub(super) fn replay_matches(
        &self,
        state: &State,
        sandbox: &Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        let Some(preparation) = state.prepared_creates.get(self.reservation) else {
            return Ok(false);
        };
        let Some(lineage) = preparation.lineage.as_ref() else {
            return Ok(false);
        };
        Ok(self.reservation == &sandbox.id
            && self.expected_revision.checked_add(1) == Some(preparation.reservation.revision)
            && self.runtime_version == preparation.reservation.plan.runtime_version
            && self.agent.owner == sandbox.owner
            && self.agent.workspace_id == lineage.workspace
            && self.agent.worktree_id == lineage.worktree
            && self.agent.agent_id == lineage.agent
            && self.agent.fingerprint()? == lineage.agent_input_fingerprint
            && self
                .agent
                .first_message
                .as_ref()
                .and_then(|first| first.purpose)
                == lineage.input_purpose)
    }

    // formal: open — Select the exact ready reservation revision before the existing warm transfer.
    pub(super) fn claim(
        self,
        state: &State,
        parent: &mut Sandbox,
        at: &str,
    ) -> Result<ClaimedPreparation, SandboxStoreError> {
        let stored = state
            .prepared_creates
            .get(self.reservation)
            .ok_or(SandboxStoreError::NotFound)?;
        if stored.reservation.revision != self.expected_revision
            || stored.lineage.is_some()
            || parent.operation_lease().is_some()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut reservation = stored.reservation.clone();
        reservation.claim(parent, self.runtime_version, at)?;
        parent.work.prepared_installation_digest = reservation.installed_request_sha256.clone();
        let context = initial_prepared_create_context(
            parent,
            self.member.to_owned(),
            stored.warm_receiver_fence,
            super::transactions::store_clock_ms()?,
        )?;
        parent.hydrate_operation_lease(Some(context.lease.clone()));
        parent.validate().map_err(corrupt)?;
        Ok(ClaimedPreparation {
            reservation,
            warm_receiver_fence: stored.warm_receiver_fence,
            context,
            agent: self.agent,
        })
    }
}

impl ClaimedPreparation {
    // formal: open — Pin the complete owner and child lineage before any candidate inserts.
    pub(super) fn stage(
        self,
        state: &mut State,
        parent: &Sandbox,
    ) -> Result<(), SandboxStoreError> {
        let prepared =
            prepared_only_child(&self.reservation.workspaces).ok_or(SandboxStoreError::Conflict)?;
        let plan = prepared_only_child(&self.reservation.plan.workspaces)
            .ok_or(SandboxStoreError::Conflict)?;
        let member = prepared_only_child(&prepared.agents).ok_or(SandboxStoreError::Conflict)?;
        let agent_plan = prepared_only_child(&plan.agents).ok_or(SandboxStoreError::Conflict)?;
        let reserved = PreparedChildIdentity {
            lifecycle: match &parent.origin {
                SandboxOrigin::Lifecycle { operation_id } => Some(operation_id),
                _ => None,
            },
            owner: parent.owner.as_str(),
            workspace: prepared.id.as_str(),
            worktree: member.worktree_id.as_str(),
            agent: member.id.as_str(),
        };
        let requested = PreparedChildIdentity {
            lifecycle: match &self.agent.origin {
                AgentOrigin::Lifecycle { operation_id } => Some(operation_id),
                _ => None,
            },
            owner: self.agent.owner.as_str(),
            workspace: self.agent.workspace_id.as_str(),
            worktree: self.agent.worktree_id.as_str(),
            agent: self.agent.agent_id.as_str(),
        };
        if !prepared_admission_lineage(reserved, requested)
            || self.agent.profile.content != agent_plan.content
        {
            return Err(SandboxStoreError::Conflict);
        }
        let digest = content_digest(&self.agent.profile.content).map_err(corrupt)?;
        let at = &self.reservation.updated_at;
        let directory = match &plan.profile.content.location {
            WorkspaceLocation::Directory { name } => Some(name.as_str()),
            _ => None,
        };
        if !prepared_stage_inputs(
            directory,
            prepared.is_ready(),
            at,
            &self.agent.event_at,
            &self.agent.profile.digest,
            &digest,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let profile = plan.profile.clone();
        let name = profile.content.workspace_name().map_err(corrupt)?;
        let mut workspace = Workspace {
            id: prepared.id.clone(),
            sandbox_id: parent.id.clone(),
            owner: parent.owner.clone(),
            origin: WorkspaceOrigin::SandboxProfile { index: 0 },
            profile,
            path: format!("/home/cma/{name}"),
            name,
            source: WorkspaceSource::Empty,
            resolved_commit: prepared.resolved_commit.clone(),
            status: WorkspaceStatus::Preparing,
            work: WorkspaceWorkState::new(at.clone()),
            next_worktree_number: 1,
            created_at: at.clone(),
            ready_at: None,
            failed: None,
            removed_at: None,
            revision: 1,
        };
        if !workspace.origin_matches_sandbox_profile(parent) {
            return Err(SandboxStoreError::Conflict);
        }
        workspace.work.execution = Some(self.reservation.plan.execution);
        workspace
            .validate_for_admission(parent, parent.status)
            .map_err(corrupt)?;
        let mut ready_view = workspace.clone();
        ready_view.status = WorkspaceStatus::Ready;
        let creation = self.agent.materialize(&ready_view)?;
        workspace.next_worktree_number = 2;
        let mut lease = ActiveOpLease::successor(
            None,
            self.context
                .keys()
                .supervisor_operation_key("prepared-workspace")
                .to_string(),
            MajorOpKind::CreateWorkspace,
            self.context.lease.owner_member.clone(),
            super::transactions::store_clock_ms()?,
        )
        .ok_or(SandboxStoreError::Conflict)?;
        lease.op_fence = prepared_workspace_predecessor(&self.context);
        workspace.hydrate_operation_lease(Some(lease));

        let provenance =
            super::provenance::creation_record(state, &self.agent, &creation.agent, parent, None)?;
        create_record!(state, workspaces, workspace.id.clone(), workspace.clone())?;
        create_record!(
            state,
            worktrees,
            member.worktree_id.clone(),
            creation.worktree.clone()
        )?;
        create_record!(state, agents, member.id.clone(), creation.agent.clone())?;
        state
            .agent_creation_provenance
            .insert(member.id.clone(), provenance);
        state
            .agent_logs
            .insert(member.id.clone(), vec![creation.initial_log]);
        stage_startup(state, &self.agent, &creation.agent)?;
        let first_command = state
            .agent_startup
            .get(&member.id)
            .ok_or(SandboxStoreError::Conflict)?
            .first_command
            .as_ref()
            .map(|first| first.record.receipt.clone());
        // Reserve the first command under ordinary bootstrap rules before attaching
        // the retained provider effects, as the Mongo admission transaction does.
        let stored_agent = state
            .agents
            .get_mut(&member.id)
            .ok_or(SandboxStoreError::Conflict)?;
        stored_agent.work.resolved_skills = member.skills.clone();
        stored_agent.work.warm_conversation_id = member.conversation_id.clone();
        stored_agent
            .work
            .validate_resolved_skills(&stored_agent.profile.content.skills)
            .map_err(corrupt)?;
        let original_agent = stored_agent.clone();
        let original_agent_lease = state
            .agent_startup
            .get(&member.id)
            .and_then(|row| row.lease.clone())
            .ok_or(SandboxStoreError::Conflict)?;
        let lineage = PreparedLineage {
            context: self.context,
            parent: parent.clone(),
            cause: None,
            workspace: prepared.id.clone(),
            worktree: member.worktree_id.clone(),
            agent: member.id.clone(),
            first_command,
            agent_input_fingerprint: creation.agent.creation_fingerprint,
            input_purpose: self
                .agent
                .first_message
                .as_ref()
                .and_then(|first| first.purpose),
            original_workspace: workspace,
            original_worktree: creation.worktree,
            original_agent,
            original_agent_lease,
            terminal: None,
            cleanup: None,
        };
        state.prepared_creates.insert(
            parent.id.clone(),
            MemoryPreparation {
                reservation: self.reservation,
                warm_receiver_fence: self.warm_receiver_fence,
                lineage: Some(lineage),
            },
        );
        Ok(())
    }
}

fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

/// Advance the retained command and settle its Agent startup lease in the candidate.
// formal: open — Bind the retained opaque row and exact key lookup to the proved command decision.
fn settle_prepared_startup<'a>(
    candidate: &'a mut State,
    agent_id: &AgentId,
) -> Result<Option<(&'a mut MemoryStartupCommand, &'a mut AdmittedAgentCommand)>, SandboxStoreError>
{
    let startup = candidate
        .agent_startup
        .get_mut(agent_id)
        .ok_or(SandboxStoreError::Conflict)?;
    let Some(first) = startup.first_command.as_mut() else {
        startup.lease = None;
        return Ok(None);
    };
    let id = &first.record.receipt.envelope.command_id;
    let key = (first.record.scope(), first.record.key_sha256.clone());
    let command = candidate
        .agent_commands
        .get_mut(id)
        .ok_or(SandboxStoreError::Conflict)?;
    if command != &first.record {
        return Err(SandboxStoreError::Conflict);
    }
    let CommandWorkState {
        deferred_attempts,
        lease,
        dispatch,
        failure,
        observation,
    } = &command.work;
    command.revision = prepared_command_revision(
        id.as_str(),
        candidate.agent_command_keys.get(&key).map(|id| id.as_str()),
        command.status,
        command.revision,
        first.release_fence,
        first.interruption.is_some(),
        PreparedCommandWork {
            deferred_attempts: deferred_attempts.len(),
            leased: lease.is_some(),
            dispatched: dispatch.is_some(),
            failed: failure.is_some(),
            observed: observation.is_some(),
        },
    )
    .ok_or(SandboxStoreError::Conflict)?;
    startup.lease = None;
    Ok(Some((first, command)))
}

#[cfg(test)]
mod tests;
