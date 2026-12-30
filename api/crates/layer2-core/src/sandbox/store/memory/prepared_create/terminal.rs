//! Compare the retained Prepared inputs before publishing one memory transaction.

use cma_operation_runner::fenced_timeout::{
    create_prepared_rules::{prepared_resources_match, PreparedResources},
    Confirmed,
};
use layer3_adapter::wire::v4::PrepareAgentResourcesResponse;

use super::super::super::{
    create_publication_rules::prepared_terminal_live,
    pause_authority::{lookup_pause_lease, PauseLeaseLookup},
    prepare_create_success, prepared_worktree_branch,
};
use super::*;
use crate::sandbox::agent_io::AgentResponseStatus;
use crate::sandbox::{AgentStatus, SandboxCredentialAuthority, WorktreeStatus};

#[derive(Clone)]
pub(super) enum PreparedTerminal {
    Succeeded {
        credential: SandboxCredentialAuthority,
        resources: Box<PrepareAgentResourcesResponse>,
    },
    RolledBack {
        cause: RollbackCause,
        release: Box<layer3_adapter::HomeVolumeAttachment>,
    },
}

impl InMemorySandboxStore {
    /// Publish the prepared Sandbox and its original children under the current
    /// numbered operation. Replays use the complete retained provider reply.
    // formal: open — Bind the parent and child preimages, provider reply and original command to one candidate swap.
    pub fn commit_prepared_create(
        &self,
        expected: &OperationContext,
        credential: &SandboxCredentialAuthority,
        resources: &PrepareAgentResourcesResponse,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let mut state = self.lock();
        let id = &expected.sandbox_id;
        let Some(parent) = state.sandboxes.get(id) else {
            return Ok(Confirmed::Superseded);
        };
        let lease = match lookup_pause_lease(&expected.lease, parent.operation_lease()) {
            PauseLeaseLookup::Missing => return Ok(Confirmed::Superseded),
            PauseLeaseLookup::StaleFence => return Ok(Confirmed::StaleFence),
            PauseLeaseLookup::Current(lease) => lease,
        };
        let Some(lineage) = state
            .prepared_creates
            .get(id)
            .and_then(|row| row.lineage.as_ref())
        else {
            return Ok(Confirmed::Superseded);
        };
        if !lineage.context.renews_receiver_operation(expected) || !lease.renews(&expected.lease) {
            return Ok(Confirmed::Superseded);
        }
        if let Some(recorded) = &lineage.terminal {
            return Ok(match recorded {
                PreparedTerminal::Succeeded {
                    credential: saved,
                    resources: returned,
                } if parent.status == SandboxStatus::Active
                    && saved == credential
                    && returned.as_ref() == resources =>
                {
                    Confirmed::Replayed(())
                }
                _ => Confirmed::Superseded,
            });
        }
        let now = super::super::transactions::store_clock_ms()?;
        if !prepared_terminal_live(
            lease.phase,
            OpExecPhase::Executing,
            lease.lease_until_ms,
            lease.deadline_at_ms,
            now,
        ) || !lineage.matches_parent(parent)
            || lineage.cause.is_some()
        {
            return Ok(Confirmed::Superseded);
        }
        if crate::seconds_from_rfc3339(at).is_none() || at < parent.updated_at.as_str() {
            return Err(SandboxStoreError::Conflict);
        }
        lineage.match_provider_resources(resources)?;
        let active = prepare_create_success(expected, parent, credential, at)?;
        let mut candidate = state.clone();
        lineage.publish_children(&mut candidate, resources, at)?;
        candidate.sandboxes.insert(id.clone(), active);
        append_sandbox_event(
            &mut candidate,
            id,
            at.into(),
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Provisioning,
                to: SandboxStatus::Active,
            },
        )?;
        candidate
            .prepared_creates
            .get_mut(id)
            .and_then(|row| row.lineage.as_mut())
            .ok_or(SandboxStoreError::Conflict)?
            .terminal = Some(PreparedTerminal::Succeeded {
            credential: credential.clone(),
            resources: Box::new(resources.clone()),
        });
        *state = candidate;
        Ok(Confirmed::Applied(()))
    }
}

impl PreparedLineage {
    fn match_provider_resources(
        &self,
        completed: &PrepareAgentResourcesResponse,
    ) -> Result<(), SandboxStoreError> {
        let ctx = &self.context;
        let returned = &completed.receipt;
        let expected_key = ctx
            .keys()
            .supervisor_operation_key("prepare_agent_resources");
        let expected_branch = prepared_worktree_branch(ctx.sandbox_id.as_str());
        let expected_home = format!("/home/cma/.cma/agents/{}/home", self.agent);
        let expected = PreparedResources {
            fence: ctx.lease.op_fence,
            operation: expected_key.as_str(),
            agent: self.agent.as_str(),
            conversation: self
                .original_agent
                .work
                .warm_conversation_id
                .as_deref()
                .ok_or(SandboxStoreError::Conflict)?,
            commit: self
                .original_workspace
                .resolved_commit
                .as_deref()
                .ok_or(SandboxStoreError::Conflict)?,
            worktree: &self.original_worktree.path,
            branch: &expected_branch,
            home: &expected_home,
        };
        let observed = PreparedResources {
            fence: completed.authority_fence,
            operation: &returned.rt_op_id,
            agent: returned.resources.agent_id.as_str(),
            conversation: returned.conversation_id.0.as_ref(),
            commit: &returned.resources.base_commit,
            worktree: &returned.resources.worktree_path,
            branch: &returned.resources.branch,
            home: &returned.resources.home,
        };
        if !prepared_resources_match(expected, observed, returned.output_stream_id.as_u128()) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }

    pub(super) fn check_children(&self, state: &State) -> Result<(), SandboxStoreError> {
        if state.workspaces.get(&self.workspace) != Some(&self.original_workspace)
            || state.worktrees.get(&self.worktree) != Some(&self.original_worktree)
            || state.agents.get(&self.agent) != Some(&self.original_agent)
        {
            return Err(SandboxStoreError::Conflict);
        }
        let startup = state
            .agent_startup
            .get(&self.agent)
            .ok_or(SandboxStoreError::Conflict)?;
        if startup.lease.as_ref() != Some(&self.original_agent_lease)
            || startup.open.is_some()
            || startup.publication.is_some()
            || startup
                .first_command
                .as_ref()
                .map(|first| &first.record.receipt)
                != self.first_command.as_ref()
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }

    fn publish_children(
        &self,
        candidate: &mut State,
        resources: &PrepareAgentResourcesResponse,
        at: &str,
    ) -> Result<(), SandboxStoreError> {
        self.check_children(candidate)?;
        let mut workspace = self.original_workspace.clone();
        let mut tree = self.original_worktree.clone();
        let mut agent = self.original_agent.clone();
        let startup = candidate
            .agent_startup
            .get_mut(&agent.id)
            .ok_or(SandboxStoreError::Conflict)?;
        workspace
            .transition(WorkspaceStatus::Ready, at.into(), None)
            .map_err(corrupt)?;
        workspace.work.reset_schedule(at.into());
        let workspace_lease = self
            .original_workspace
            .operation_lease()
            .ok_or(SandboxStoreError::Conflict)?;
        workspace.work.next_fence = workspace
            .work
            .next_fence
            .max(next_fence(workspace_lease.op_fence)?);
        tree.transition(WorktreeStatus::Ready).map_err(corrupt)?;
        tree.branch.clone_from(&resources.receipt.resources.branch);
        let generation = self.context.runtime_generation;
        let conversation: &str = resources.receipt.conversation_id.0.as_ref();
        agent.conversation.conversation_id = Some(conversation.to_owned());
        agent.conversation.runtime_generation = Some(generation);
        let fence = self
            .original_agent_lease
            .op_fence
            .max(resources.authority_fence);
        agent.work.settle(at.into());
        agent.work.next_fence = agent.work.next_fence.max(next_fence(fence)?);
        agent.hydrate_operation_fence(fence);
        agent
            .transition(AgentStatus::Ready, at.into(), None)
            .map_err(corrupt)?;
        let logs = [
            AgentLogKind::ConversationOpened {
                conversation_id: conversation.into(),
                runtime_generation: generation,
            },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Starting,
                to: AgentStatus::Ready,
            },
        ];
        let entries = candidate
            .agent_logs
            .get_mut(&agent.id)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        for kind in logs {
            agent.conversation.last_seq = agent
                .conversation
                .last_seq
                .checked_add(1)
                .ok_or(SandboxStoreError::SequenceConflict)?;
            entries.push(AgentLogEntry {
                agent_id: agent.id.clone(),
                seq: agent.conversation.last_seq,
                appended_at: at.into(),
                kind,
            });
        }
        if let Some(first) = &mut startup.first_command {
            let id = &first.record.receipt.envelope.command_id;
            let key = (first.record.scope(), first.record.key_sha256.clone());
            let command = candidate
                .agent_commands
                .get_mut(id)
                .ok_or(SandboxStoreError::Conflict)?;
            if first.release_fence.is_some()
                || first.interruption.is_some()
                || candidate.agent_command_keys.get(&key) != Some(id)
                || command != &first.record
                || command.status != AgentResponseStatus::Queued
                || command.work != Default::default()
            {
                return Err(SandboxStoreError::Conflict);
            }
            command.revision = command
                .revision
                .checked_add(1)
                .ok_or(SandboxStoreError::Conflict)?;
            first.release_fence = Some(self.original_agent_lease.op_fence);
        }
        startup.lease = None;
        let resolved_commit = resources.receipt.resources.base_commit.clone();
        candidate.workspaces.insert(workspace.id.clone(), workspace);
        candidate.worktrees.insert(tree.id.clone(), tree);
        candidate.agents.insert(agent.id.clone(), agent);
        for event in [
            SandboxEventKind::WorkspaceReady {
                workspace_id: self.workspace.clone(),
                resolved_commit,
            },
            SandboxEventKind::AgentStatusChanged {
                agent_id: self.agent.clone(),
                from: AgentStatus::Starting,
                to: AgentStatus::Ready,
            },
        ] {
            append_sandbox_event(candidate, &self.context.sandbox_id, at.into(), event)?;
        }
        Ok(())
    }
}

pub(super) fn next_fence(fence: u64) -> Result<u64, SandboxStoreError> {
    fence
        .checked_add(1)
        .filter(|next| *next <= i64::MAX as u64)
        .ok_or(SandboxStoreError::Conflict)
}
