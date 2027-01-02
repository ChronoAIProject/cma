use cma_sandbox_domain::workspace_bootstrap::workspace_profile_slot_matches;
use serde::{Deserialize, Serialize};

use crate::ids::{SandboxId, SubjectId, WorkspaceId};
use crate::profiles::{validate_workspace_name, WorkspaceProfileSnapshot};

use super::lifecycle::{ActiveOpLease, MajorOpKind};
use super::{Sandbox, SandboxModelError, TypedFailure, WorkspaceStatus, WorkspaceWorkState};

/// The Sandbox home that every Workspace, Worktree and Agent file path is under.
pub(crate) const SANDBOX_HOME: &str = "/home/cma/";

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

impl Workspace {
    pub fn operation_kind(&self) -> Option<MajorOpKind> {
        match self.status {
            WorkspaceStatus::Preparing => Some(MajorOpKind::CreateWorkspace),
            WorkspaceStatus::Removing => Some(MajorOpKind::RemoveWorkspace),
            WorkspaceStatus::Ready | WorkspaceStatus::Failed | WorkspaceStatus::Removed => None,
        }
    }

    pub fn has_pending_operation(&self) -> bool {
        self.operation_kind().is_some()
    }

    pub fn work_is_settled(&self) -> bool {
        !self.has_pending_operation() && self.work.lease.is_none()
    }

    /// Read the exact numbered operation projected by the store.
    pub fn operation_lease(&self) -> Option<&ActiveOpLease> {
        self.work.op_lease.as_ref()
    }

    pub fn hydrate_operation_lease(&mut self, lease: Option<ActiveOpLease>) {
        self.work.op_lease = lease;
    }

    pub fn is_initial_preparation(&self) -> bool {
        self.status == WorkspaceStatus::Preparing
            && self.resolved_commit.is_none()
            && self.work.prepare_recovery.is_none()
    }

    pub fn is_unclaimed_initial_prepare(&self) -> bool {
        self.is_initial_preparation()
            && self.work.lease.is_none()
            && self.work.next_fence == 1
            && self.work.attempts == 0
    }

    // formal: no decision — Project the ordinary schedule for the runner's due check.
    pub fn work_schedule(&self) -> cma_operation_runner::writer::WorkSchedule<'_> {
        cma_operation_runner::writer::WorkSchedule {
            status: self.status,
            ready_at: &self.work.ready_at,
            lease_until: self
                .work
                .lease
                .as_ref()
                .map(|lease| lease.expires_at.as_str()),
        }
    }

    // formal: no decision — Forward the Workspace schedule and the supplied observation time.
    pub fn operation_is_due(&self, now: &str) -> bool {
        cma_operation_runner::writer::due(self.work_schedule(), now)
    }

    pub const REMOVAL_SANDBOX_PAUSED_CLASS: &'static str = "sandbox_paused";
    pub const PAUSED_REMOVAL_RECOVERY: &'static str =
        "Resume the Sandbox, then retry Delete workspace.";

    /// Bind profile-origin admission to the exact slot in the parent snapshot.
    // formal: blocked — Match the profile at the stored origin index. | cross-crate call | Sandbox Domain proves workspace_profile_slot_matches. This function passes the stored slot and the profile identity. | sandbox::workspace::tests::origin_matches_sandbox_profile_uses_the_stored_slot
    pub fn origin_matches_sandbox_profile(&self, sandbox: &Sandbox) -> bool {
        workspace_profile_slot_matches(
            &sandbox.profile.content.workspace_profiles,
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

    pub fn validate_origin(&self) -> Result<(), SandboxModelError> {
        if let Some(execution) = self.work.execution {
            execution.validate()?;
        }
        if let WorkspaceOrigin::Trigger { launch_id }
        | WorkspaceOrigin::Lifecycle {
            operation_id: launch_id,
        } = &self.origin
        {
            if launch_id.trim().is_empty()
                || launch_id.len() > 128
                || launch_id.chars().any(char::is_control)
            {
                return Err(SandboxModelError::invalid_value("workspace.origin"));
            }
        }
        Ok(())
    }

    pub fn validate_prerequisites(&self, sandbox: &Sandbox) -> Result<(), SandboxModelError> {
        self.validate_for_admission(sandbox, super::SandboxStatus::Active)
    }

    pub fn validate_for_admission(
        &self,
        sandbox: &Sandbox,
        allowed_status: super::SandboxStatus,
    ) -> Result<(), SandboxModelError> {
        if sandbox.id != self.sandbox_id || sandbox.owner != self.owner {
            return Err(SandboxModelError::Prerequisite {
                resource: "workspace",
                detail: "sandbox lineage does not match",
            });
        }
        if sandbox.status != allowed_status {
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

    /// Claim scheduling metadata after the caller checks numbered operation custody.
    pub fn claim_work(
        &mut self,
        holder: String,
        now: &str,
        expires_at: String,
    ) -> Result<u64, SandboxModelError> {
        if !self.operation_is_due(now) {
            return Err(SandboxModelError::invalid_value("workspace.work.lease"));
        }
        self.work.claim(holder, now, expires_at)
    }

    // formal: blocked — Render the verified normalized ASCII bytes into the legacy Workspace record. | Legacy Workspace aggregate | Only an exact valid hexadecimal input replaces the resolved commit; invalid input leaves the record unchanged. | sandbox::tests::resolved_workspace_commit_keeps_exact_normalization_and_refusal
    pub fn record_resolved_commit(&mut self, commit: String) -> Result<(), SandboxModelError> {
        let invalid = || SandboxModelError::invalid_value("workspace.resolved_commit");
        let resolved = cma_operation_runner::fenced_timeout::create_workspace_setup::workspace_resolved_commit(&commit)
            .ok_or_else(invalid)?;
        let resolved = String::from_utf8(resolved).map_err(|_| invalid())?;
        self.resolved_commit = Some(resolved);
        Ok(())
    }

    // formal: blocked — Install the exact proved transition frame into the legacy aggregate, including original stamps. | Legacy Workspace aggregate | Failure shape and lifecycle edge precede commit presence and revision; only selected fields are installed. | sandbox::tests::transition_contract::workspace_lifecycle_matches_the_transition_contract
    pub fn transition(
        &mut self,
        next: WorkspaceStatus,
        at: String,
        failure: Option<TypedFailure>,
    ) -> Result<(), SandboxModelError> {
        let frame = cma_operation_runner::fenced_timeout::create_workspace_terminal_frame::workspace_transition_frame(
            self.status,
            next,
            self.revision,
            self.resolved_commit.is_some(),
            failure,
            at,
            self.ready_at.clone(),
            self.removed_at.clone(),
        )?;
        self.status = frame.status;
        self.failed = frame.failure;
        self.revision = frame.revision;
        self.ready_at = frame.ready_at;
        self.removed_at = frame.removed_at;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::WorkspaceProfileRef;

    #[test]
    fn origin_matches_sandbox_profile_uses_the_stored_slot() {
        let mut parent = crate::sandbox::tests::sandbox();
        let mut child = crate::sandbox::tests::workspace();
        assert!(child.origin_matches_sandbox_profile(&parent));

        child.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
        assert!(!child.origin_matches_sandbox_profile(&parent));

        let first_id = child.profile.id.clone();
        let first_revision = child.profile.revision;
        parent.profile.content.workspace_profiles = vec![
            WorkspaceProfileRef::new(first_id.clone(), first_revision),
            WorkspaceProfileRef::new(crate::WorkspaceProfileId("wkp_second".into()), 9),
        ];
        assert!(child.origin_matches_sandbox_profile(&parent));

        child.profile.id = crate::WorkspaceProfileId("wkp_second".into());
        assert!(!child.origin_matches_sandbox_profile(&parent));

        child.profile.id = first_id;
        child.profile.revision = 9;
        assert!(!child.origin_matches_sandbox_profile(&parent));

        child.origin = WorkspaceOrigin::SandboxProfile { index: 1 };
        child.profile.id = crate::WorkspaceProfileId("wkp_second".into());
        assert!(child.origin_matches_sandbox_profile(&parent));

        child.origin = WorkspaceOrigin::SandboxProfile { index: 2 };
        assert!(!child.origin_matches_sandbox_profile(&parent));
    }
}
