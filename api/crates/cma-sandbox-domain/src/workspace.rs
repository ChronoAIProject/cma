use serde::{Deserialize, Serialize};

use crate::profiles::{validate_workspace_name, WorkspaceProfileSnapshot};
use cma_runtime_wire::workspace::{WorkspaceRequest, WorkspaceSource as RuntimeSource};
use cma_types::{content_digest, SandboxId, SubjectId, WorkspaceId};

use crate::lease::{removal_parts, valid_removal, ActiveOpLease, MajorOpKind, RemovalIdentity};
use crate::status::{AgentStatus, SandboxStatus, WorkspaceStatus};
use crate::store::SandboxStoreError;
use crate::typed_failure::TypedFailure;
use crate::workspace_bootstrap::{workspace_profile_slot_matches, BootstrapWorkspace};
use crate::workspace_prepare_observations::{
    WorkspacePrepareObservation, WorkspacePrepareObservations,
};
use crate::workspace_work::WorkspaceWorkState;
use crate::SandboxModelError;

mod ordinary;
pub use ordinary::{
    workspace_initial_preparation, workspace_operation_kind, workspace_pending_operation,
    workspace_unclaimed_prepare, workspace_work_settled,
};

/// The Sandbox home that every Workspace, Worktree and Agent file path is under.
pub use crate::worktree::SANDBOX_HOME;

/// Why this workspace was admitted. Profile entries use the stable index as
/// their replay identity; a sandbox worker fence is deliberately excluded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkspaceOrigin {
    Manual,
    SandboxProfile { index: u16 },
    Trigger { launch_id: String },
    Lifecycle { operation_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkspaceSource {
    RepositorySnapshot {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_commit: Option<String>,
    },
    PublicRepositorySnapshot {
        url: String,
        commit: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_commit: Option<String>,
    },
    GitRepository {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
    },
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub origin: WorkspaceOrigin,
    pub profile: WorkspaceProfileSnapshot,
    pub name: String,
    pub path: String,
    pub source: WorkspaceSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_commit: Option<String>,
    pub status: WorkspaceStatus,
    pub work: WorkspaceWorkState,
    pub next_worktree_number: u64,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<TypedFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_at: Option<String>,
    pub revision: u64,
}

impl crate::worktree::WorktreeWorkspace for Workspace {
    fn id(&self) -> &WorkspaceId {
        &self.id
    }

    fn sandbox_id(&self) -> &SandboxId {
        &self.sandbox_id
    }

    fn owner(&self) -> &SubjectId {
        &self.owner
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn status(&self) -> WorkspaceStatus {
        self.status
    }
}

/// Borrowed parent identity and retained profile-child references.
pub trait WorkspaceSandbox {
    fn sandbox_id(&self) -> &SandboxId;
    fn owner(&self) -> &SubjectId;
    fn status(&self) -> SandboxStatus;
    fn workspace_profiles(&self) -> &[crate::profiles::WorkspaceProfileRef];
}

impl Workspace {
    // formal: core — Select the operation from the actual retained status. | workspace::ordinary::workspace_operation_kind
    pub fn operation_kind(&self) -> Option<MajorOpKind> {
        workspace_operation_kind(self.status)
    }

    // formal: core — Test the actual retained status for a pending operation. | workspace::ordinary::workspace_pending_operation
    pub fn has_pending_operation(&self) -> bool {
        workspace_pending_operation(self.status)
    }

    // formal: core — Check the actual retained status and ordinary lease. | workspace::ordinary::workspace_work_settled
    pub fn work_is_settled(&self) -> bool {
        workspace_work_settled(self.status, self.work.lease.as_ref())
    }

    /// Read the exact numbered operation projected by the store.
    pub fn operation_lease(&self) -> Option<&ActiveOpLease> {
        self.work.operation_lease()
    }

    pub fn hydrate_operation_lease(&mut self, lease: Option<ActiveOpLease>) {
        self.work.hydrate_operation_lease(lease);
    }

    // formal: core — Pass the retained status, resolved commit and preparation recovery. | workspace::ordinary::workspace_initial_preparation
    pub fn is_initial_preparation(&self) -> bool {
        workspace_initial_preparation(
            self.status,
            self.resolved_commit.as_deref(),
            self.work.prepare_recovery.as_deref(),
        )
    }

    // formal: core — Pass the original preparation, lease and counter fields. | workspace::ordinary::workspace_unclaimed_prepare
    pub fn is_unclaimed_initial_prepare(&self) -> bool {
        workspace_unclaimed_prepare(
            self.status,
            self.resolved_commit.as_deref(),
            self.work.prepare_recovery.as_deref(),
            self.work.lease.as_ref(),
            self.work.next_fence,
            self.work.attempts,
        )
    }

    pub const INITIALIZATION_DISCARDED_CLASS: &'static str = "workspace_initialize_discarded";

    pub const REMOVAL_SANDBOX_PAUSED_CLASS: &'static str = "sandbox_paused";
    pub const PAUSED_REMOVAL_RECOVERY: &'static str =
        "Resume the Sandbox, then retry Delete workspace.";

    /// Bind profile-origin admission to the exact slot in the parent snapshot.
    // formal: core — Match the profile at the stored origin index. | workspace_bootstrap::workspace_profile_slot_matches
    pub fn origin_matches_sandbox_profile(&self, sandbox: &impl WorkspaceSandbox) -> bool {
        workspace_profile_slot_matches(
            sandbox.workspace_profiles(),
            self.bootstrap_profile_slot(),
            self.profile.id.as_str(),
            self.profile.revision,
        )
    }

    // formal: no decision — Borrow the profile index only from a profile origin.
    pub fn bootstrap_profile_slot(&self) -> Option<u16> {
        match &self.origin {
            WorkspaceOrigin::SandboxProfile { index } => Some(*index),
            _ => None,
        }
    }

    // formal: no decision — Project the stored Workspace bootstrap fields.
    pub fn workspace_bootstrap_child(&self) -> BootstrapWorkspace<'_> {
        BootstrapWorkspace {
            sandbox_id: self.sandbox_id.as_str(),
            owner: self.owner.as_str(),
            status: self.status,
            profile_slot: self.bootstrap_profile_slot(),
            profile_id: self.profile.id.as_str(),
            profile_revision: self.profile.revision,
            has_work_lease: self.work.lease.is_some(),
            failed: self.failed.is_some(),
            removed: self.removed_at.is_some(),
        }
    }

    // formal: open — Prove execution refusal precedence and the exact origin text route.
    pub fn validate_origin(&self) -> Result<(), SandboxModelError> {
        if let Some(execution) = self.work.execution {
            execution.validate()?;
        }
        if let WorkspaceOrigin::Trigger { launch_id }
        | WorkspaceOrigin::Lifecycle {
            operation_id: launch_id,
        } = &self.origin
        {
            if !crate::sandbox_origin::valid_origin_text(launch_id) {
                return Err(SandboxModelError::invalid_value("workspace.origin"));
            }
        }
        Ok(())
    }

    // formal: open — Prove exact Active parent status and lineage validation.
    pub fn validate_prerequisites(
        &self,
        sandbox: &impl WorkspaceSandbox,
    ) -> Result<(), SandboxModelError> {
        self.validate_for_admission(sandbox, SandboxStatus::Active)
    }

    // formal: open — Prove lineage, status, path, revision and counter refusal priority.
    pub fn validate_for_admission(
        &self,
        sandbox: &impl WorkspaceSandbox,
        allowed_status: SandboxStatus,
    ) -> Result<(), SandboxModelError> {
        if sandbox.sandbox_id() != &self.sandbox_id || sandbox.owner() != &self.owner {
            return Err(SandboxModelError::Prerequisite {
                resource: "workspace",
                detail: "sandbox lineage does not match",
            });
        }
        if sandbox.status() != allowed_status {
            return Err(SandboxModelError::Prerequisite {
                resource: "workspace",
                detail: "sandbox is not active",
            });
        }
        validate_workspace_name(&self.name)
            .map_err(|_| SandboxModelError::invalid_value("workspace.name"))?;
        self.validate_origin()?;
        if self.path != format!("{SANDBOX_HOME}{}", self.name) || self.revision == 0 {
            return Err(SandboxModelError::invalid_value("workspace.path"));
        }
        if self.work.next_fence == 0 || self.next_worktree_number == 0 {
            return Err(SandboxModelError::invalid_value("workspace.work"));
        }
        Ok(())
    }

    // formal: open — Prove accepted hexadecimal length and exact lowercase projection.
    pub fn record_resolved_commit(&mut self, commit: String) -> Result<(), SandboxModelError> {
        if !crate::workspace_commit::valid_workspace_commit(&commit) {
            return Err(SandboxModelError::invalid_value(
                "workspace.resolved_commit",
            ));
        }
        self.resolved_commit = Some(commit.to_ascii_lowercase());
        Ok(())
    }

    // formal: open — Prove refusal order and the exact fields changed by each status.
    pub fn transition(
        &mut self,
        next: WorkspaceStatus,
        at: String,
        failure: Option<TypedFailure>,
    ) -> Result<(), SandboxModelError> {
        if (next == WorkspaceStatus::Failed) != failure.is_some() {
            return Err(SandboxModelError::invalid_value("workspace.failed"));
        }
        let status = self.status.transition(next)?;
        if next == WorkspaceStatus::Ready && self.resolved_commit.is_none() {
            return Err(SandboxModelError::invalid_value(
                "workspace.resolved_commit",
            ));
        }
        let revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| SandboxModelError::invalid_value("workspace.revision"))?;
        self.status = status;
        self.failed = failure;
        match next {
            WorkspaceStatus::Ready => {
                self.ready_at = Some(at.clone());
            }
            WorkspaceStatus::Removed => self.removed_at = Some(at.clone()),
            _ => {}
        }
        self.revision = revision;
        Ok(())
    }
}

impl Workspace {
    /// Qualify the numbered admission before publishing Workspace removal.
    // formal: open — Bind the operation prefix to the actual Workspace before valid_removal.
    pub fn has_valid_removal_lease(&self, lease: &ActiveOpLease) -> bool {
        valid_removal(
            self.status,
            self.revision,
            lease,
            removal_identity(&format!("workspace:{}:", self.id), &lease.op_id),
        )
    }

    // formal: no decision — Format the Workspace ID and the predecessor's write fence.
    pub fn removal_successor_id(&self, previous: &ActiveOpLease) -> String {
        format!("workspace:{}:remove-after:{}", self.id, previous.op_fence)
    }
}

// formal: open — Prove the exact prefix and suffix route before removal_parts.
fn removal_identity(prefix: &str, operation_id: &str) -> Option<RemovalIdentity> {
    let (kind, suffix) = operation_id.strip_prefix(prefix)?.split_once(':')?;
    removal_parts(kind, suffix.as_bytes(), suffix.parse::<u64>().ok())
}

impl Workspace {
    // formal: open — Prove the child status matrix and classification route.
    pub fn removal_agent_action(parent: SandboxStatus, child: AgentStatus) -> Option<MajorOpKind> {
        use crate::admission::{
            classify_request, AdmissionDecision, AdmissionRequest, AdmissionState,
        };

        let requested = match (parent, child) {
            (SandboxStatus::Paused, AgentStatus::Deleting) => {
                return Some(MajorOpKind::DeleteAgent)
            }
            (SandboxStatus::Paused, status) if status != AgentStatus::Deleted => {
                AdmissionRequest::DeleteAgent(status)
            }
            (SandboxStatus::Active, AgentStatus::Stopped | AgentStatus::Failed) => {
                AdmissionRequest::DeleteAgent(child)
            }
            // The Removing Workspace owns this Stop even if the child
            // was already paused by an earlier parent operation.
            (SandboxStatus::Active, AgentStatus::Paused) => return Some(MajorOpKind::StopAgent),
            (SandboxStatus::Active, status) if status.is_live() => {
                AdmissionRequest::StopAgent(status)
            }
            _ => return None,
        };
        if !matches!(
            classify_request(AdmissionState::new(parent), requested),
            AdmissionDecision::Admit | AdmissionDecision::Preempt
        ) {
            return None;
        }
        match requested {
            AdmissionRequest::StopAgent(_) => Some(MajorOpKind::StopAgent),
            AdmissionRequest::DeleteAgent(_) => Some(MajorOpKind::DeleteAgent),
            _ => None,
        }
    }
}

impl Workspace {
    // formal: open — Prove the exact fields and source projection before JSON hashing.
    pub fn prepare_recovery_binding(&self) -> Result<String, SandboxStoreError> {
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
    // formal: open — Prove the exact runtime request and source/connection projection.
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
    // formal: open — Prove retained evidence identity and attempt ordering.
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
    // formal: open — Prove exact last attempt selection and source-commit update.
    pub fn settle_prepare_recovery(&mut self, operation_id: &str, failure: Option<&TypedFailure>) {
        let Some(attempt) = self
            .work
            .prepare_recovery
            .as_mut()
            .and_then(|recovery| recovery.attempts.last_mut())
            .filter(|attempt| attempt.operation_id == operation_id)
        else {
            return;
        };
        attempt.failed = failure.cloned();
        if failure.is_none() {
            if let WorkspaceSource::RepositorySnapshot { source_commit, .. }
            | WorkspaceSource::PublicRepositorySnapshot { source_commit, .. } = &self.source
            {
                attempt.initialized_source_commit = source_commit.clone();
            }
        }
    }
}

impl Workspace {
    // formal: open — Prove the exact preparation and request routing.
    pub fn record_prepare_observation(
        &mut self,
        sample: WorkspacePrepareObservation,
        terminal: bool,
    ) {
        if !self.is_initial_preparation() {
            return;
        }
        let Ok(request) = self.original_prepare_request() else {
            return;
        };
        WorkspacePrepareObservations::record(
            &mut self.work.prepare_observations,
            request.operation_id,
            request.request_sha256,
            sample,
            terminal,
        );
    }
}
