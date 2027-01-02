//! Explicit, immutable admission for never-ready Workspace preparation retries.
use super::store::SandboxStoreError;
use super::{Sandbox, SandboxStatus, TypedFailure, Workspace, WorkspaceSource, WorkspaceStatus};
use crate::{profiles::content_digest, Caller, Capability, SubjectId};
use layer3_adapter::{WorkspaceReceipt, WorkspaceRequest, WorkspaceSource as RuntimeSource};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspacePrepareRecoveryCompletion {
    pub prepared: WorkspaceReceipt,
    pub preserved_path: String,
    pub original_journal_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspacePrepareRecoveryAttempt {
    pub operation_id: String,
    pub requested_by: SubjectId,
    pub admitted_at: String,
    pub original_failure: TypedFailure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<TypedFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion: Option<WorkspacePrepareRecoveryCompletion>,
    /// Source commit verified by the atomic initialization receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initialized_source_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observations: Option<Box<super::WorkspacePrepareObservations>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspacePrepareRecovery {
    pub binding_sha256: String,
    pub original: WorkspaceRequest,
    pub attempts: Vec<WorkspacePrepareRecoveryAttempt>,
}

impl Workspace {
    pub const INITIALIZATION_DISCARDED_CLASS: &str = "workspace_initialize_discarded";

    fn prepare_recovery_binding(&self) -> Result<String, SandboxStoreError> {
        let source = match &self.source {
            WorkspaceSource::RepositorySnapshot { url, reference, .. } => {
                WorkspaceSource::RepositorySnapshot {
                    url: url.clone(),
                    reference: reference.clone(),
                    source_commit: None,
                }
            }
            WorkspaceSource::PublicRepositorySnapshot { url, commit, .. } => {
                WorkspaceSource::PublicRepositorySnapshot {
                    url: url.clone(),
                    commit: commit.clone(),
                    source_commit: None,
                }
            }
            source => source.clone(),
        };
        content_digest(&serde_json::json!({
            "id": self.id, "sandbox_id": self.sandbox_id, "owner": self.owner,
            "origin": self.origin, "profile": self.profile, "name": self.name,
            "path": self.path, "source": source, "created_at": self.created_at,
            "execution": self.work.execution,
        }))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    }

    pub fn original_prepare_request(&self) -> Result<WorkspaceRequest, SandboxStoreError> {
        let execution = self
            .work
            .execution
            .ok_or(SandboxStoreError::WorkspaceRecoveryConflict)?;
        let source = match &self.source {
            WorkspaceSource::RepositorySnapshot { url, reference, .. } => {
                RuntimeSource::RepositorySnapshot {
                    url: url.clone(),
                    reference: reference.clone(),
                }
            }
            WorkspaceSource::PublicRepositorySnapshot { url, commit, .. } => {
                RuntimeSource::PublicRepositorySnapshot {
                    url: url.clone(),
                    commit: commit.clone(),
                }
            }
            WorkspaceSource::GitRepository { url, reference } => RuntimeSource::Clone {
                url: url.clone(),
                reference: reference.clone(),
            },
            WorkspaceSource::Empty => RuntimeSource::Init,
        };
        let connection = match &self.profile.content.location {
            crate::profiles::WorkspaceLocation::RepositorySnapshot { connection_id, .. } => {
                connection_id.clone()
            }
            _ => None,
        };
        Ok(WorkspaceRequest::with_clone_depth(
            format!("workspace:{}:prepare:v1", self.id),
            self.id.as_str(),
            self.name.clone(),
            source,
            execution.clone_depth,
        )
        .with_repository_connection(connection))
    }

    pub fn validate_prepare_recovery_binding(&self) -> Result<(), SandboxStoreError> {
        if let Some(recovery) = &self.work.prepare_recovery {
            if let WorkspaceSource::RepositorySnapshot { source_commit, .. }
            | WorkspaceSource::PublicRepositorySnapshot { source_commit, .. } = &self.source
            {
                let attempt = recovery.attempts.last();
                let matches_completion =
                    match attempt.and_then(|attempt| attempt.completion.as_ref()) {
                        Some(completion) => {
                            source_commit.is_some()
                                && source_commit == &completion.prepared.source_commit
                        }
                        None => {
                            source_commit.as_ref()
                                == attempt
                                    .and_then(|attempt| attempt.initialized_source_commit.as_ref())
                        }
                    };
                if !matches_completion {
                    return Err(SandboxStoreError::WorkspaceRecoveryConflict);
                }
            }
            if recovery.binding_sha256 != self.prepare_recovery_binding()?
                || recovery.original != self.original_prepare_request()?
                || recovery.attempts.is_empty()
                || recovery.attempts.len() > 64
            {
                return Err(SandboxStoreError::WorkspaceRecoveryConflict);
            }
        }
        Ok(())
    }

    /// Settle the attempt with the result verified by its numbered operation.
    // formal: blocked — Apply the verified settlement to the actual last recovery attempt and source fields. | Legacy Workspace recovery aggregate | Only the matching last attempt receives the exact failure and successful snapshot source commit. | sandbox::store::memory::workspace_lifecycle::renewal_tests::prepare_recovery_refuses_an_older_discard_at_the_same_timestamp
    pub fn settle_prepare_recovery(&mut self, operation_id: &str, failure: Option<&TypedFailure>) {
        use cma_operation_runner::fenced_timeout::create_workspace_terminal_frame::{
            workspace_recovery_settlement, WorkspaceRecoverySource, WorkspaceRecoverySourceWrite,
        };
        let attempt = self
            .work
            .prepare_recovery
            .as_mut()
            .and_then(|recovery| recovery.attempts.last_mut());
        let source = match &self.source {
            WorkspaceSource::RepositorySnapshot { source_commit, .. }
            | WorkspaceSource::PublicRepositorySnapshot { source_commit, .. } => {
                WorkspaceRecoverySource::Snapshot(source_commit.as_ref())
            }
            _ => WorkspaceRecoverySource::Other,
        };
        let plan = workspace_recovery_settlement(
            attempt.as_ref().map(|attempt| attempt.operation_id.as_str()),
            operation_id,
            failure,
            source,
        );
        if let (Some(attempt), Some(plan)) = (attempt, plan) {
            attempt.failed = plan.failure.cloned();
            if let WorkspaceRecoverySourceWrite::Replace(commit) = plan.source_commit {
                attempt.initialized_source_commit = commit.cloned();
            }
        }
    }

    /// Read a previously accepted recovery for this actor and operation.
    pub fn prepare_recovery_replay(
        &self,
        caller: &Caller,
        operation_id: &str,
    ) -> Result<Option<&WorkspacePrepareRecoveryAttempt>, SandboxStoreError> {
        let admin = caller.authorization.allows(Capability::ControlAnySandbox);
        if !admin
            && (!caller.authorization.allows(Capability::UseOwnSandboxes)
                || caller.subject != self.owner)
        {
            return Err(SandboxStoreError::NotFound);
        }
        if operation_id.is_empty()
            || operation_id.len() > 128
            || !operation_id
                .bytes()
                .all(|v| v.is_ascii_alphanumeric() || matches!(v, b'_' | b'-'))
        {
            return Err(SandboxStoreError::WorkspaceRecoveryConflict);
        }
        self.validate_prepare_recovery_binding()?;
        let Some(recovery) = &self.work.prepare_recovery else {
            return Ok(None);
        };
        let attempt = recovery
            .attempts
            .iter()
            .find(|attempt| attempt.operation_id == operation_id);
        match attempt {
            Some(attempt) if attempt.requested_by != caller.subject => {
                Err(SandboxStoreError::WorkspaceRecoveryConflict)
            }
            attempt => Ok(attempt),
        }
    }

    /// Check aggregate prerequisites for a new recovery after checking for replay.
    /// The admitting store also proves the failed preparation was discarded and
    /// reacquires the name under the same transaction as the child-absence checks.
    pub fn prepare_recovery_failure(
        &self,
        parent: &Sandbox,
        has_agents: bool,
        has_worktrees: bool,
    ) -> Result<&TypedFailure, SandboxStoreError> {
        if parent.id != self.sandbox_id
            || parent.owner != self.owner
            || parent.status != SandboxStatus::Active
            || parent.in_flight_operation().is_some()
            || parent.lifecycle.checkpoint_capture.is_some()
            || parent.lifecycle.runtime_provision.is_some()
            || parent.lifecycle.home_recovery.is_some()
            || parent.lifecycle.unpublished_recovery.is_some()
            || parent.lifecycle.failed_provision.is_some()
            || parent.work.lease.is_some()
            || self.status != WorkspaceStatus::Failed
            || self.ready_at.is_some()
            || self.resolved_commit.is_some()
            || self.removed_at.is_some()
            || self.operation_lease().is_some()
            || self.work.lease.is_some()
            || self.next_worktree_number != 1
            || has_agents
            || has_worktrees
        {
            return Err(SandboxStoreError::WorkspaceRecoveryConflict);
        }
        self.validate_prerequisites(parent)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        if content_digest(&self.profile.content)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
            != self.profile.digest
        {
            return Err(SandboxStoreError::WorkspaceRecoveryConflict);
        }
        let profile_source = match &self.profile.content.location {
            crate::profiles::WorkspaceLocation::RepositorySnapshot { url, reference, .. } => {
                WorkspaceSource::RepositorySnapshot {
                    url: url.clone(),
                    reference: reference.clone(),
                    source_commit: None,
                }
            }
            crate::profiles::WorkspaceLocation::PublicRepositorySnapshot {
                url, commit, ..
            } => WorkspaceSource::PublicRepositorySnapshot {
                url: url.clone(),
                commit: commit.clone(),
                source_commit: None,
            },
            crate::profiles::WorkspaceLocation::GitRepository { url, reference } => {
                WorkspaceSource::GitRepository {
                    url: url.clone(),
                    reference: reference.clone(),
                }
            }
            crate::profiles::WorkspaceLocation::Directory { .. } => WorkspaceSource::Empty,
        };
        if profile_source != self.source
            || self.profile.content.workspace_name().ok().as_deref() != Some(self.name.as_str())
            || !self.origin_matches_sandbox_profile(parent)
        {
            return Err(SandboxStoreError::WorkspaceRecoveryConflict);
        }
        self.failed
            .as_ref()
            .filter(|failure| {
                // The historical public recovery contract used `prepare_failed`
                // for a confirmed terminal preparation failure.
                matches!(
                    failure.class.as_str(),
                    "prepare_failed" | Self::INITIALIZATION_DISCARDED_CLASS
                )
            })
            .ok_or(SandboxStoreError::WorkspaceRecoveryConflict)
    }

    /// Reconstruct the recorded aggregate shape for an already accepted recovery.
    /// Stores expose replay of persisted attempts through `prepare_recovery_replay`.
    pub fn admit_prepare_recovery(
        &mut self,
        parent: &Sandbox,
        caller: &Caller,
        operation_id: &str,
        has_agents: bool,
        has_worktrees: bool,
        now: String,
    ) -> Result<(), SandboxStoreError> {
        if self
            .prepare_recovery_replay(caller, operation_id)?
            .is_some()
        {
            return Ok(());
        }
        let failure = self
            .prepare_recovery_failure(parent, has_agents, has_worktrees)?
            .clone();
        let mut recovery = match &self.work.prepare_recovery {
            Some(value) => {
                if value.attempts.len() >= 64
                    || value.attempts.last().is_none_or(|a| {
                        a.failed.is_none()
                            || a.completion.is_some()
                            || a.initialized_source_commit.is_some()
                    })
                {
                    return Err(SandboxStoreError::WorkspaceRecoveryConflict);
                }
                value.as_ref().clone()
            }
            None => WorkspacePrepareRecovery {
                binding_sha256: self.prepare_recovery_binding()?,
                original: self.original_prepare_request()?,
                attempts: Vec::new(),
            },
        };
        let revision = self
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        recovery.attempts.push(WorkspacePrepareRecoveryAttempt {
            operation_id: operation_id.into(),
            requested_by: caller.subject.clone(),
            admitted_at: now.clone(),
            original_failure: failure,
            failed: None,
            completion: None,
            initialized_source_commit: None,
            observations: None,
        });
        self.work.prepare_recovery = Some(Box::new(recovery));
        self.work.reset_schedule(now);
        // This guarded admission is the only Failed -> Preparing path.
        self.status = WorkspaceStatus::Preparing;
        self.failed = None;
        self.revision = revision;
        Ok(())
    }
}
