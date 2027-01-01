use serde::{Deserialize, Serialize};

use crate::profiles::WorkspaceProfileSnapshot;
use cma_runtime_wire::workspace::WorkspaceRequest;
use cma_types::{content_digest, SandboxId, SubjectId, WorkspaceId};

use crate::lease::{ActiveOpLease, MajorOpKind};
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
pub mod preparation;
pub mod record;
pub mod removal;
pub use ordinary::{
    workspace_initial_preparation, workspace_operation_kind, workspace_pending_operation,
    workspace_unclaimed_prepare, workspace_work_settled,
};

use preparation::{
    asked_source, attempt_settlement, found_commit_is_proved, observed_parts, recovery_is_kept,
    request_parts, AttemptEvidence, AttemptSettlement, KeptRecovery, RequestParts, SourceView,
};
use record::{
    workspace_accepted, workspace_origin_accepted, workspace_step, WorkspaceForm, WorkspaceParent,
};
use removal::{removal_admitted, removal_child_action};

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

impl WorkspaceOrigin {
    // formal: blocked — Borrow the launch or the operation that asked for this Workspace. | Serde | The verifier cannot see a type whose codec is derived. | workspace_record::each_origin_gives_its_own_operation
    pub fn operation(&self) -> Option<&str> {
        match self {
            Self::Manual | Self::SandboxProfile { .. } => None,
            Self::Trigger { launch_id } => Some(launch_id),
            Self::Lifecycle { operation_id } => Some(operation_id),
        }
    }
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

impl WorkspaceSource {
    // formal: blocked — Borrow the address, the reference and the commits of the stored source. | Serde | The verifier cannot see a type whose codec is derived. | workspace_preparation::each_source_gives_its_own_parts
    pub fn view(&self) -> SourceView<'_> {
        match self {
            Self::RepositorySnapshot {
                url,
                reference,
                source_commit,
            } => SourceView::Snapshot {
                url,
                reference: reference.as_deref(),
                found: source_commit.as_deref(),
            },
            Self::PublicRepositorySnapshot {
                url,
                commit,
                source_commit,
            } => SourceView::PublicSnapshot {
                url,
                commit,
                found: source_commit.as_deref(),
            },
            Self::GitRepository { url, reference } => SourceView::Repository {
                url,
                reference: reference.as_deref(),
            },
            Self::Empty => SourceView::Empty,
        }
    }

    // formal: blocked — Own the parts of a source in the stored form. | Serde | The verifier cannot see a type whose codec is derived. | workspace_preparation::each_source_gives_its_own_parts
    pub fn from_view(view: SourceView<'_>) -> Self {
        let owned = |text: Option<&str>| text.map(str::to_owned);
        match view {
            SourceView::Snapshot {
                url,
                reference,
                found,
            } => Self::RepositorySnapshot {
                url: url.to_owned(),
                reference: owned(reference),
                source_commit: owned(found),
            },
            SourceView::PublicSnapshot { url, commit, found } => Self::PublicRepositorySnapshot {
                url: url.to_owned(),
                commit: commit.to_owned(),
                source_commit: owned(found),
            },
            SourceView::Repository { url, reference } => Self::GitRepository {
                url: url.to_owned(),
                reference: owned(reference),
            },
            SourceView::Empty => Self::Empty,
        }
    }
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
    // formal: no decision — Borrow the field.
    fn id(&self) -> &WorkspaceId {
        &self.id
    }

    // formal: no decision — Borrow the field.
    fn sandbox_id(&self) -> &SandboxId {
        &self.sandbox_id
    }

    // formal: no decision — Borrow the field.
    fn owner(&self) -> &SubjectId {
        &self.owner
    }

    // formal: no decision — Borrow the field.
    fn name(&self) -> &str {
        &self.name
    }

    // formal: no decision — Read the field.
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
    // formal: no decision — Borrow the operation lease of the work state.
    pub fn operation_lease(&self) -> Option<&ActiveOpLease> {
        self.work.operation_lease()
    }

    // formal: no decision — Store the lease that the store read with this Workspace.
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

    // formal: core — Pass the execution limits and the stored name of the origin. | workspace::record::workspace_origin_accepted
    pub fn validate_origin(&self) -> Result<(), SandboxModelError> {
        workspace_origin_accepted(self.work.execution, self.origin.operation())
    }

    // formal: no decision — Ask for an active Sandbox.
    pub fn validate_prerequisites(
        &self,
        sandbox: &impl WorkspaceSandbox,
    ) -> Result<(), SandboxModelError> {
        self.validate_for_admission(sandbox, SandboxStatus::Active)
    }

    // formal: core — Pass the parts of the Sandbox, the parts of this Workspace and the asked status. | workspace::record::workspace_accepted
    pub fn validate_for_admission(
        &self,
        sandbox: &impl WorkspaceSandbox,
        allowed_status: SandboxStatus,
    ) -> Result<(), SandboxModelError> {
        workspace_accepted(
            WorkspaceParent {
                sandbox: sandbox.sandbox_id().as_str(),
                owner: sandbox.owner().as_str(),
                status: sandbox.status(),
            },
            WorkspaceForm {
                sandbox: self.sandbox_id.as_str(),
                owner: self.owner.as_str(),
                name: &self.name,
                path: &self.path,
                execution: self.work.execution,
                origin: self.origin.operation(),
                revision: self.revision,
                next_fence: self.work.next_fence,
                next_worktree_number: self.next_worktree_number,
            },
            allowed_status,
        )
    }

    // formal: core — Ask for a commit of 40 or 64 hexadecimal digits, then store it in lower case. | workspace_commit::valid_workspace_commit
    pub fn record_resolved_commit(&mut self, commit: String) -> Result<(), SandboxModelError> {
        if !crate::workspace_commit::valid_workspace_commit(&commit) {
            return Err(SandboxModelError::invalid_value(
                "workspace.resolved_commit",
            ));
        }
        self.resolved_commit = Some(commit.to_ascii_lowercase());
        Ok(())
    }

    // formal: core — Pass the stored status, revision and commit, then write the step that the rule gives. | workspace::record::workspace_step
    pub fn transition(
        &mut self,
        next: WorkspaceStatus,
        at: String,
        failure: Option<TypedFailure>,
    ) -> Result<(), SandboxModelError> {
        let step = workspace_step(
            self.status,
            self.revision,
            self.resolved_commit.as_deref(),
            next,
            failure.as_ref(),
        )?;
        self.status = step.status;
        self.failed = failure;
        if step.ready {
            self.ready_at = Some(at);
        } else if step.removed {
            self.removed_at = Some(at);
        }
        self.revision = step.revision;
        Ok(())
    }
}

impl Workspace {
    /// Qualify the numbered admission before publishing Workspace removal.
    // formal: core — Pass the stored status and revision, the lease and the Workspace ID. | workspace::removal::removal_admitted
    pub fn has_valid_removal_lease(&self, lease: &ActiveOpLease) -> bool {
        removal_admitted(self.status, self.revision, lease, self.id.as_str())
    }

    // formal: no decision — Format the Workspace ID and the predecessor's write fence.
    pub fn removal_successor_id(&self, previous: &ActiveOpLease) -> String {
        format!("workspace:{}:remove-after:{}", self.id, previous.op_fence)
    }
}

impl Workspace {
    // formal: core — Pass both statuses. | workspace::removal::removal_child_action
    pub fn removal_agent_action(parent: SandboxStatus, child: AgentStatus) -> Option<MajorOpKind> {
        removal_child_action(parent, child)
    }
}

impl Workspace {
    // formal: core — Take the source as it was asked for, then give every field to the digest. | workspace::preparation::asked_source
    pub fn prepare_recovery_binding(&self) -> Result<String, SandboxStoreError> {
        self.binding_digest(&WorkspaceSource::from_view(asked_source(
            self.source.view(),
        )))
    }

    // formal: blocked — Name the given source and the stored fields by one digest. | serde_json, sha2 | The verifier has no contract for JSON text or its digest. | workspace_preparation::the_digest_covers_the_exact_fields
    fn binding_digest(&self, source: &WorkspaceSource) -> Result<String, SandboxStoreError> {
        content_digest(&serde_json::json!({
            "id": self.id, "sandbox_id": self.sandbox_id, "owner": self.owner,
            "origin": self.origin, "profile": self.profile, "name": self.name,
            "path": self.path, "source": source, "created_at": self.created_at,
            "execution": self.work.execution,
        }))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    }

    // formal: core — Take the parts that the rule gives, or refuse without execution limits. | workspace::preparation::request_parts
    pub fn original_prepare_request(&self) -> Result<WorkspaceRequest, SandboxStoreError> {
        let location = &self.profile.content.location;
        request_parts(self.work.execution, self.source.view(), location)
            .map(|parts| self.prepare_request(parts))
            .ok_or(SandboxStoreError::WorkspaceRecoveryConflict)
    }

    // formal: no decision — Name the operation after this Workspace and seal the request.
    fn prepare_request(&self, parts: RequestParts) -> WorkspaceRequest {
        WorkspaceRequest::with_clone_depth(
            format!("workspace:{}:prepare:v1", self.id),
            self.id.as_str(),
            self.name.clone(),
            parts.source,
            parts.clone_depth,
        )
        .with_repository_connection(parts.connection)
    }

    // formal: no decision — Check the commit that was found, then the kept recovery.
    pub fn validate_prepare_recovery_binding(&self) -> Result<(), SandboxStoreError> {
        self.check_found_commit()?;
        self.check_kept_recovery()
    }

    // formal: core — Pass the source and what the newest attempt proved. | workspace::preparation::found_commit_is_proved
    fn check_found_commit(&self) -> Result<(), SandboxStoreError> {
        let recovery = self.work.prepare_recovery.as_deref().map(|recovery| {
            recovery.attempts.last().map(|attempt| AttemptEvidence {
                completed: attempt
                    .completion
                    .as_ref()
                    .map(|completion| completion.prepared.source_commit.as_deref()),
                initialized: attempt.initialized_source_commit.as_deref(),
            })
        });
        found_commit_is_proved(self.source.view(), recovery)
            .then_some(())
            .ok_or(SandboxStoreError::WorkspaceRecoveryConflict)
    }

    // formal: core — Pass the kept recovery beside the digest and the request of this Workspace. | workspace::preparation::recovery_is_kept
    fn check_kept_recovery(&self) -> Result<(), SandboxStoreError> {
        let recovery = self.work.prepare_recovery.as_deref();
        let now = recovery
            .map(|_| {
                Ok((
                    self.prepare_recovery_binding()?,
                    self.original_prepare_request()?,
                ))
            })
            .transpose()?;
        let kept = recovery
            .zip(now.as_ref())
            .map(|(recovery, (binding, request))| KeptRecovery {
                kept_binding: &recovery.binding_sha256,
                binding,
                kept_request: &recovery.original,
                request,
                attempts: recovery.attempts.len(),
            });
        recovery_is_kept(kept)
            .then_some(())
            .ok_or(SandboxStoreError::WorkspaceRecoveryConflict)
    }

    // formal: core — Pass the newest attempt and the outcome, then write what the rule gives. | workspace::preparation::attempt_settlement
    pub fn settle_prepare_recovery(&mut self, operation_id: &str, failure: Option<&TypedFailure>) {
        let recovery = self.work.prepare_recovery.as_mut();
        let Some(attempt) = recovery.and_then(|recovery| recovery.attempts.last_mut()) else {
            return;
        };
        let newest = Some(attempt.operation_id.as_str());
        match attempt_settlement(newest, operation_id, failure.is_some(), self.source.view()) {
            AttemptSettlement::Other => return,
            AttemptSettlement::Outcome => {}
            AttemptSettlement::Initialized(found) => {
                attempt.initialized_source_commit = found.map(str::to_owned);
            }
        }
        attempt.failed = failure.cloned();
    }

    // formal: core — Ask for the parts of a first preparation, then keep the sample under its request. | workspace::preparation::observed_parts
    pub fn record_prepare_observation(
        &mut self,
        sample: WorkspacePrepareObservation,
        terminal: bool,
    ) {
        let Some(parts) = observed_parts(
            self.status,
            self.resolved_commit.as_deref(),
            self.work.prepare_recovery.as_deref(),
            self.work.execution,
            self.source.view(),
            &self.profile.content.location,
        ) else {
            return;
        };
        let request = self.prepare_request(parts);
        WorkspacePrepareObservations::record(
            &mut self.work.prepare_observations,
            request.operation_id,
            request.request_sha256,
            sample,
            terminal,
        );
    }
}
