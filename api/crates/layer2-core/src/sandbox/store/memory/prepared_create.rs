//! Own the Prepared hierarchy and its original startup command under one lock.

use cma_operation_runner::fenced_timeout::{OperationContext, RollbackCause};

use super::super::{initial_prepared_create_context, prepared_workspace_predecessor};
use super::agent_lifecycle::startup::stage_startup;
use super::*;
use crate::profiles::{content_digest, WorkspaceLocation};
use crate::sandbox::agent_io::AdmissionReceipt;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::{
    AgentOrigin, SandboxOrigin, WarmSandbox, WarmSandboxState, WorkspaceOrigin, WorkspaceSource,
    WorkspaceStatus, WorkspaceWorkState,
};

mod custody;
mod rollback;
mod terminal;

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
    terminal: Option<terminal::PreparedTerminal>,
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
        let [prepared] = self.reservation.workspaces.as_slice() else {
            return Err(SandboxStoreError::Conflict);
        };
        let [plan] = self.reservation.plan.workspaces.as_slice() else {
            return Err(SandboxStoreError::Conflict);
        };
        let ([member], [agent_plan]) = (prepared.agents.as_slice(), plan.agents.as_slice()) else {
            return Err(SandboxStoreError::Conflict);
        };
        let (
            SandboxOrigin::Lifecycle { operation_id },
            AgentOrigin::Lifecycle {
                operation_id: agent_op,
            },
        ) = (&parent.origin, &self.agent.origin)
        else {
            return Err(SandboxStoreError::Conflict);
        };
        if operation_id != agent_op
            || parent.owner != self.agent.owner
            || self.agent.workspace_id != prepared.id
            || self.agent.agent_id != member.id
            || self.agent.worktree_id != member.worktree_id
            || self.agent.profile.content != agent_plan.content
            || self.agent.profile.digest
                != content_digest(&self.agent.profile.content).map_err(corrupt)?
            || !prepared.is_ready()
            || !matches!(
                plan.profile.content.location,
                WorkspaceLocation::Directory { .. }
            )
        {
            return Err(SandboxStoreError::Conflict);
        }
        let at = &self.reservation.updated_at;
        if &self.agent.event_at != at {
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
        let mut creation = self.agent.materialize(&ready_view)?;
        creation.agent.work.resolved_skills = member.skills.clone();
        creation.agent.work.warm_conversation_id = member.conversation_id.clone();
        creation
            .agent
            .work
            .validate_resolved_skills(&creation.agent.profile.content.skills)
            .map_err(corrupt)?;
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
        let original_agent = state
            .agents
            .get(&member.id)
            .ok_or(SandboxStoreError::Conflict)?
            .clone();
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

#[cfg(test)]
mod tests;
