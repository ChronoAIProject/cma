//! Bind the provider's final cleanup to the Prepared worker's original Home.

use cma_operation_runner::fenced_timeout::{Confirmed, QuiescenceProof};
use layer3_adapter::{agent_sandbox::NativePoolCleanup, HomeVolumeAttachment};

use super::super::super::{
    create_publication_rules::{
        prepared_cleanup_member, prepared_terminal_live, PreparedCleanupMember,
    },
    pause_authority::{lookup_pause_lease, PauseLeaseLookup},
    prepare_create_failure,
};
use super::terminal::PreparedTerminal;
use super::*;
use crate::sandbox::agent_io::{AgentResponseStatus, CommandFailure, CommandFailureCode};
use crate::sandbox::{AgentStatus, TypedFailure, WorktreeStatus};

impl InMemorySandboxStore {
    /// Store the exact cleanup checkpoint from the live fenced provider path.
    // formal: open — Bind the admitted Home and exact provider finality before writing one cleanup checkpoint.
    pub fn checkpoint_prepared_cleanup(
        &self,
        expected: &OperationContext,
        proof: &QuiescenceProof,
        cleanup: &NativePoolCleanup,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let mut state = self.lock();
        let state = &mut *state;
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
            .get_mut(id)
            .and_then(|row| row.lineage.as_mut())
        else {
            return Ok(Confirmed::Superseded);
        };
        if !lineage.context.renews_receiver_operation(expected)
            || !lineage.matches_parent(parent)
            || !proof.matches(expected)
            || lineage.cause.is_none()
            || !prepared_terminal_live(
                lease.phase,
                OpExecPhase::FencingRollback,
                lease.lease_until_ms,
                lease.deadline_at_ms,
                super::super::transactions::store_clock_ms()?,
            )
        {
            return Ok(Confirmed::Superseded);
        }
        verified_release_home(parent, cleanup)?;
        if let Some(known) = &lineage.cleanup {
            return Ok(if known == cleanup {
                Confirmed::Replayed(())
            } else {
                Confirmed::Superseded
            });
        }
        lineage.cleanup = Some(cleanup.clone());
        Ok(Confirmed::Applied(()))
    }

    /// Publish failure after the recorded provider finality and checkpoint.
    // formal: open — Match the durable checkpoint, current numbered custody and original children before swapping the Failed candidate.
    pub fn commit_prepared_create_rollback(
        &self,
        expected: &OperationContext,
        proof: &QuiescenceProof,
        cause: RollbackCause,
        cleanup: &NativePoolCleanup,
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
        if !lineage.context.renews_receiver_operation(expected)
            || !lease.renews(&expected.lease)
            || !proof.matches(expected)
            || lineage.cause != Some(cause)
            || lineage.cleanup.as_ref() != Some(cleanup)
        {
            return Ok(Confirmed::Superseded);
        }
        if let Some(terminal) = &lineage.terminal {
            return Ok(match terminal {
                PreparedTerminal::RolledBack {
                    cause: recorded, ..
                } if *recorded == cause && parent.status == SandboxStatus::Failed => {
                    Confirmed::Replayed(())
                }
                _ => Confirmed::Superseded,
            });
        }
        if !lineage.matches_parent(parent)
            || !prepared_terminal_live(
                lease.phase,
                OpExecPhase::FencingRollback,
                lease.lease_until_ms,
                lease.deadline_at_ms,
                super::super::transactions::store_clock_ms()?,
            )
        {
            return Ok(Confirmed::Superseded);
        }
        if crate::seconds_from_rfc3339(at).is_none() || at < parent.updated_at.as_str() {
            return Err(SandboxStoreError::Conflict);
        }
        let home = verified_release_home(parent, cleanup)?;
        let mut next = parent.clone();
        let native = next
            .lifecycle
            .home
            .as_deref_mut()
            .and_then(|home| home.native_pool.as_deref_mut())
            .ok_or(SandboxStoreError::Conflict)?;
        native.cleanup = Some(cleanup.clone());
        let (failed, failure) = prepare_create_failure(next, cause, at)?;
        let mut candidate = state.clone();
        lineage.fail_children(&mut candidate, &failure, at)?;
        candidate.sandboxes.insert(id.clone(), failed);
        append_sandbox_event(
            &mut candidate,
            id,
            at.into(),
            SandboxEventKind::Failed { failure },
        )?;
        candidate
            .prepared_creates
            .get_mut(id)
            .and_then(|row| row.lineage.as_mut())
            .ok_or(SandboxStoreError::Conflict)?
            .terminal = Some(PreparedTerminal::RolledBack {
            cause,
            release: Box::new(home),
        });
        *state = candidate;
        Ok(Confirmed::Applied(()))
    }

    /// Read the Home release owed by Prepared rollback under its original fence.
    pub fn prepared_home_release(&self, id: &SandboxId) -> Option<(u64, HomeVolumeAttachment)> {
        let state = self.lock();
        let lineage = state.prepared_creates.get(id)?.lineage.as_ref()?;
        match lineage.terminal.as_ref()? {
            PreparedTerminal::RolledBack { release, .. } => Some((
                lineage.context.lease.originating_fence(),
                release.as_ref().clone(),
            )),
            PreparedTerminal::Succeeded { .. } => None,
        }
    }
}

// formal: open — Match the canonical Claim and Home before applying the proved member check.
fn verified_release_home(
    parent: &Sandbox,
    cleanup: &NativePoolCleanup,
) -> Result<HomeVolumeAttachment, SandboxStoreError> {
    cleanup.validate().map_err(corrupt)?;
    let home = parent
        .lifecycle
        .home
        .as_deref()
        .ok_or(SandboxStoreError::Conflict)?;
    let claim = home
        .retained_native_claim()
        .ok_or(SandboxStoreError::Conflict)?;
    let attachment = home.attachment().ok_or(SandboxStoreError::Conflict)?;
    let origin = attachment
        .receipt
        .native_authority
        .as_deref()
        .ok_or(SandboxStoreError::Conflict)?;
    if cleanup.claim.as_ref() != Some(claim)
        || origin.claim != *claim
        || cleanup.request != claim.request
    {
        return Err(SandboxStoreError::Conflict);
    }
    let members: Vec<_> = cleanup
        .members
        .iter()
        .map(|member| PreparedCleanupMember {
            name: &member.name,
            sandbox_uid: &member.uid,
            pvc_uid: member.pvc_uid.as_deref(),
        })
        .collect();
    let name = claim
        .sandbox_name
        .as_deref()
        .ok_or(SandboxStoreError::Conflict)?;
    if prepared_cleanup_member((name, &origin.sandbox_uid, &origin.pvc_uid), &members).is_none() {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(attachment)
}

impl PreparedLineage {
    fn fail_children(
        &self,
        candidate: &mut State,
        failure: &TypedFailure,
        at: &str,
    ) -> Result<(), SandboxStoreError> {
        self.check_children(candidate)?;
        let mut workspace = self.original_workspace.clone();
        workspace
            .transition(WorkspaceStatus::Failed, at.into(), Some(failure.clone()))
            .map_err(corrupt)?;
        let mut tree = self.original_worktree.clone();
        tree.transition(WorktreeStatus::Failed).map_err(corrupt)?;
        let mut agent = self.original_agent.clone();
        if let Some(first) = agent.conversation.first_message.as_mut() {
            first.fail_startup(at.into()).map_err(corrupt)?;
        }
        agent.work.settle(at.into());
        agent.fail(failure.clone(), at.into()).map_err(corrupt)?;
        agent.conversation.last_seq = agent
            .conversation
            .last_seq
            .checked_add(1)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        candidate
            .agent_logs
            .get_mut(&agent.id)
            .ok_or(SandboxStoreError::SequenceConflict)?
            .push(AgentLogEntry {
                agent_id: agent.id.clone(),
                seq: agent.conversation.last_seq,
                appended_at: at.into(),
                kind: AgentLogKind::StatusChanged {
                    from: AgentStatus::Starting,
                    to: AgentStatus::Failed,
                },
            });
        if let Some((_, command)) = settle_prepared_startup(candidate, &agent.id)? {
            command.status = AgentResponseStatus::Failed;
            command.work.failure = Some(CommandFailure {
                at: at.into(),
                code: CommandFailureCode::RuntimeUnavailable,
            });
            command.validate().map_err(corrupt)?;
        }
        candidate.workspaces.insert(workspace.id.clone(), workspace);
        candidate.worktrees.insert(tree.id.clone(), tree);
        candidate.agents.insert(agent.id.clone(), agent);
        append_sandbox_event(
            candidate,
            &self.context.sandbox_id,
            at.into(),
            SandboxEventKind::AgentStatusChanged {
                agent_id: self.agent.clone(),
                from: AgentStatus::Starting,
                to: AgentStatus::Failed,
            },
        )?;
        Ok(())
    }
}
