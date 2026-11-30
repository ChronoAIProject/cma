//! Atomic in-memory aggregate/event commits share the persisted store guards.
use super::*;

#[async_trait]
impl SandboxTransactionStore for InMemorySandboxStore {
    async fn commit(&self, transaction: SandboxTransaction) -> Result<(), SandboxStoreError> {
        let released_image = match &transaction {
            SandboxTransaction::SaveSandboxAndAppend {
                sandbox,
                released_runtime: Some(release),
                ..
            } => self
                .managed_runtime_for_release(sandbox, release)
                .map(|(_, image)| image.to_owned()),
            _ => None,
        };
        let mut state = self.lock();
        let mut candidate = state.clone();
        match transaction {
            SandboxTransaction::CreateWorktreeAndAgent {
                worktree,
                agent,
                event_at,
                event,
            } => {
                if agent.worktree_id != worktree.id || agent.sandbox_id != worktree.sandbox_id {
                    return Err(SandboxStoreError::InvalidTransaction("lineage mismatch"));
                }
                let sandbox_id = worktree.sandbox_id.clone();
                let worktree_id = worktree.id.clone();
                let agent_id = agent.id.clone();
                create_record!(candidate, worktrees, worktree_id, *worktree)?;
                create_record!(candidate, agents, agent_id, *agent)?;
                append_sandbox_event(&mut candidate, &sandbox_id, event_at, event)?;
            }
            SandboxTransaction::SaveSandboxAndAppend {
                command_revival,
                released_runtime: _,
                expected_revision,
                sandbox,
                event_at,
                event,
            } => {
                let current = candidate
                    .sandboxes
                    .get(&sandbox.id)
                    .ok_or(SandboxStoreError::NotFound)?;
                let runtime_target =
                    if let Some(request) = current.newly_admitted_automatic_update(&sandbox) {
                        let policy = candidate
                            .automatic_runtime_update_policy
                            .as_ref()
                            .filter(|policy| policy.admits(request, &event_at))
                            .ok_or(SandboxStoreError::Conflict)?;
                        let image = released_image
                            .as_deref()
                            .filter(|image| *image == request.target_version)
                            .ok_or(SandboxStoreError::Conflict)?;
                        Some(
                            crate::sandbox::AutomaticRuntimeUpdateTarget::for_resume(
                                current,
                                image,
                                &event_at,
                                policy.clone(),
                            )
                            .ok_or(SandboxStoreError::Conflict)?,
                        )
                    } else {
                        None
                    };
                if let Some(proof) = &command_revival {
                    command_revival::validate(
                        &mut candidate,
                        proof,
                        &sandbox,
                        &event_at,
                        &event,
                        runtime_target,
                    )?;
                }
                let id = sandbox.id.clone();
                if candidate.sandboxes.get(&id).is_some_and(|current| {
                    current.owner != sandbox.owner
                        || current
                            .validate_retirement_archive_successor(&sandbox)
                            .is_err()
                        || current
                            .validate_unpublished_recovery_save(&sandbox)
                            .is_err()
                        || current
                            .validate_service_access_transaction(&sandbox, &event, &event_at)
                            .is_err()
                        || crate::sandbox::ProvisioningExecution::validate_successor(
                            current.work.execution,
                            sandbox.work.execution,
                        )
                        .is_err()
                        || current
                            .validate_checkpoint_capture_successor(&sandbox)
                            .is_err()
                        || current.origin != sandbox.origin
                        || current
                            .validate_runtime_generation_successor(&sandbox)
                            .is_err()
                }) {
                    return Err(SandboxStoreError::Conflict);
                }
                save_record!(
                    candidate,
                    sandboxes,
                    id.clone(),
                    expected_revision,
                    *sandbox
                )?;
                append_sandbox_event(&mut candidate, &id, event_at, event)?;
                if let Some(proof) = command_revival {
                    proof
                        .require_current()
                        .map_err(|_| SandboxStoreError::Conflict)?;
                }
            }
            SandboxTransaction::SaveWorkspaceAndAppend {
                expected_revision,
                workspace,
                event_at,
                event,
                ..
            } => {
                let id = workspace.id.clone();
                let sandbox_id = workspace.sandbox_id.clone();
                if candidate.workspaces.get(&id).is_some_and(|current| {
                    crate::sandbox::ProvisioningExecution::validate_successor(
                        current.work.execution,
                        workspace.work.execution,
                    )
                    .is_err()
                }) {
                    return Err(SandboxStoreError::Conflict);
                }
                save_record!(candidate, workspaces, id, expected_revision, *workspace)?;
                append_sandbox_event(&mut candidate, &sandbox_id, event_at, event)?;
            }
        }
        *state = candidate;
        Ok(())
    }
}
