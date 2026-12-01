use async_trait::async_trait;

use crate::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use crate::ids::WorkspaceId;
use crate::profiles::validate_workspace_name;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::workspace::SANDBOX_HOME;
use crate::sandbox::{
    AgentStatus, SandboxOrigin, SandboxStatus, WorkspaceOrigin, WorkspaceStatus, Worktree,
};

use super::{
    Agent, Sandbox, SandboxStoreError, Workspace, WorkspaceEffectState, WorkspaceEffectTarget,
};

pub type WorkspaceDueKey = (String, WorkspaceId);
pub type WorkspaceDuePage = (Vec<WorkspaceId>, Option<WorkspaceDueKey>);

impl WorkspaceEffectState {
    pub(super) fn admitted(
        previous: Option<&Self>,
        workspace: &Workspace,
        kind: MajorOpKind,
        at: i64,
    ) -> Result<Self, SandboxStoreError> {
        let operation = match kind {
            MajorOpKind::CreateWorkspace => format!("workspace:{}:create", workspace.id),
            MajorOpKind::RemoveWorkspace => {
                format!("workspace:{}:remove:{}", workspace.id, workspace.revision)
            }
            _ => return Err(SandboxStoreError::Conflict),
        };
        let mut lease = ActiveOpLease::successor(
            previous.map(|state| &state.lease),
            operation,
            kind,
            "workspace-admission".into(),
            at,
        )
        .ok_or(SandboxStoreError::Conflict)?;
        lease.lease_until_ms = at;
        Ok(Self {
            originating_fence: lease.op_fence,
            lease,
            target: None,
            agents: Vec::new(),
            worktrees: Vec::new(),
            directory_removal: None,
        })
    }
}

impl WorkspaceEffectTarget {
    pub(super) fn from_parent(
        workspace: &Workspace,
        parent: &Sandbox,
    ) -> Result<Self, SandboxStoreError> {
        if workspace.sandbox_id != parent.id
            || workspace.owner != parent.owner
            || !parent.credential.delivered
            || parent.lifecycle.checkpoint_capture.is_some()
            || parent.retirement_archive_pending()
            || (parent.status != SandboxStatus::Active
                && !workspace.profile_bootstrap_is_ready(parent))
        {
            return Err(SandboxStoreError::Conflict);
        }
        let runtime = parent.runtime.as_ref().ok_or(SandboxStoreError::Conflict)?;
        let generation = runtime
            .provision_generation
            .filter(|generation| {
                *generation > 0 && *generation == parent.lifecycle.runtime_generation_high_water
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let boot = runtime
            .boot_id
            .as_ref()
            .filter(|id| !id.is_empty())
            .ok_or(SandboxStoreError::Conflict)?;
        let home = parent
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or(SandboxStoreError::Conflict)?
            .identity()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok(Self {
            runtime: runtime.runtime_id.clone(),
            generation,
            boot: boot.clone(),
            home,
        })
    }
}

impl Workspace {
    /// Identify the root checkout and any Agent directories outside it.
    pub fn removal_directory_paths<'a>(
        &self,
        agents: impl IntoIterator<Item = &'a Agent>,
        worktrees: impl IntoIterator<Item = &'a Worktree>,
    ) -> Result<Vec<(String, String)>, SandboxStoreError> {
        let invalid = || SandboxStoreError::Corrupt("invalid Workspace removal directory".into());
        let valid_segment = |value: &str| {
            !matches!(value, "" | "." | "..")
                && !value.contains('/')
                && !value.chars().any(char::is_control)
        };
        if !valid_segment(self.id.as_str())
            || validate_workspace_name(&self.name).is_err()
            || self.path != format!("{SANDBOX_HOME}{}", self.name)
        {
            return Err(invalid());
        }
        for tree in worktrees {
            if tree
                .name
                .strip_prefix("wt-")
                .and_then(|number| number.parse::<u64>().ok())
                .is_none_or(|number| number == 0)
                || tree.path != format!("{}/.worktrees/{}", self.path, tree.name)
            {
                return Err(invalid());
            }
        }
        // The root tombstone covers the validated checkout descendants.
        let mut paths = vec![(self.id.to_string(), self.path.clone())];
        for agent in agents {
            let slot = agent.id.as_str();
            if !valid_segment(slot) {
                return Err(invalid());
            }
            paths.push((slot.to_owned(), format!("{SANDBOX_HOME}.cma/agents/{slot}")));
        }
        Ok(paths)
    }

    /// Select the next Agent operation while a Workspace removal holds its admitted victim set.
    pub fn removal_agent_action(parent: SandboxStatus, child: AgentStatus) -> Option<MajorOpKind> {
        use crate::sandbox::lifecycle::{
            admit, AdmissionDecision, AdmissionRequest, AdmissionState,
        };

        let (kind, requested) = match (parent, child) {
            (
                SandboxStatus::Active,
                AgentStatus::Starting
                | AgentStatus::Ready
                | AgentStatus::Working
                | AgentStatus::WaitingApproval,
            ) => (MajorOpKind::StopAgent, AdmissionRequest::StopAgent(child)),
            (SandboxStatus::Active, AgentStatus::Stopped | AgentStatus::Failed)
            | (
                SandboxStatus::Paused,
                AgentStatus::Paused | AgentStatus::Stopped | AgentStatus::Failed,
            ) => (
                MajorOpKind::DeleteAgent,
                AdmissionRequest::DeleteAgent(child),
            ),
            _ => return None,
        };
        matches!(
            admit(AdmissionState::new(parent), requested),
            AdmissionDecision::Admit | AdmissionDecision::Preempt
        )
        .then_some(kind)
    }

    /// Allow the declared profile child to initialize once its parent has a bound runtime.
    pub fn profile_bootstrap_is_ready(&self, parent: &Sandbox) -> bool {
        let bootstrapping = match (&parent.status, &parent.origin) {
            (SandboxStatus::Provisioning, SandboxOrigin::Lifecycle { operation_id }) => {
                parent.accepts_lifecycle_bootstrap(operation_id)
            }
            (SandboxStatus::Provisioning, _) => true,
            _ => false,
        };
        bootstrapping
            && self.status == WorkspaceStatus::Preparing
            && self.sandbox_id == parent.id
            && self.owner == parent.owner
            && matches!(self.origin, WorkspaceOrigin::SandboxProfile { .. })
            && self.origin_matches_sandbox_profile(parent)
            && parent.credential.delivered
            && parent
                .lifecycle
                .home
                .as_ref()
                .is_some_and(|home| home.receipt.is_some() && !home.released)
            && parent.runtime.as_ref().is_some_and(|binding| {
                let generation = parent.lifecycle.runtime_generation_high_water;
                generation > 0
                    && binding.provision_generation == Some(generation)
                    && binding
                        .boot_id
                        .as_ref()
                        .is_some_and(|boot| !boot.is_empty())
            })
    }
}

/// Exact receipts for a Workspace whose preparation completed before admission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspacePreparationCompletion {
    pub prepare: layer3_adapter::WorkspaceReceipt,
    pub setup: layer3_adapter::SetupReceipt,
}

/// Durable workspace lifecycle discovery and lease fencing.
#[async_trait]
pub trait WorkspaceWorkerStore: Send + Sync {
    /// Read current custody and the fence that originally admitted the operation.
    async fn workspace_operation(
        &self,
        _workspace: &Workspace,
    ) -> Result<(ActiveOpLease, u64), SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "fenced Workspace operation custody is unavailable",
        ))
    }

    /// Convert an in-flight removal when the persisted parent proves it is offline.
    async fn settle_offline_workspace_work(
        &self,
        _workspace: &Workspace,
        _at: String,
    ) -> Result<bool, SandboxStoreError> {
        Ok(false)
    }

    /// Read the agents named by the admitted Workspace removal.
    async fn workspace_removal_agents(
        &self,
        _claimed: &Workspace,
    ) -> Result<Vec<Agent>, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "Workspace removal victim inventory is unavailable",
        ))
    }

    /// Under the exact removal custody, stage the next child control or return final Agents.
    /// A pending child leaves the Workspace scheduled for another pass.
    async fn advance_workspace_removal_children(
        &self,
        _claimed: &Workspace,
        _parent: &Sandbox,
        _lease: &ActiveOpLease,
        _at: &str,
    ) -> Result<Option<Vec<Agent>>, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "Workspace removal child control is unavailable",
        ))
    }

    /// Fence normal completion after the original operation budget expires.
    async fn fence_expired_workspace_effect(
        &self,
        _claimed: &Workspace,
        _lease: &ActiveOpLease,
    ) -> Result<(), SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "fenced Workspace rollback is unavailable",
        ))
    }

    /// Bind the first effect to one parent incarnation across worker takeovers.
    async fn pin_workspace_effect_target(
        &self,
        _claimed: &Workspace,
        _lease: &ActiveOpLease,
        _parent: &Sandbox,
        _removal_agents: &[Agent],
    ) -> Result<(), SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "Workspace effect target custody is unavailable",
        ))
    }

    /// Publish a verified initialization and its event under the same operation.
    async fn publish_workspace_initialization(
        &self,
        _claimed: &Workspace,
        _parent: &Sandbox,
        _lease: &ActiveOpLease,
        _initialized: Workspace,
        _at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "fenced Workspace initialization publication is unavailable",
        ))
    }

    /// Publish failed initialization after the admitted effect has been cleared.
    async fn publish_workspace_initialization_discard(
        &self,
        _claimed: &Workspace,
        _parent: &Sandbox,
        _lease: &ActiveOpLease,
        _at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "Workspace discard publication is unavailable",
        ))
    }

    /// Publish completion after the runtime confirms the requested removal.
    async fn publish_workspace_removal(
        &self,
        _claimed: &Workspace,
        _parent: &Sandbox,
        _lease: &ActiveOpLease,
        _at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "fenced Workspace removal publication is unavailable",
        ))
    }

    /// Carry the due record through claim so stale selections cannot claim a successor.
    async fn due_workspace_work_in(
        &self,
        _scope: &WorkScope<'_>,
        _now: &str,
        _after: Option<&ScopedCursor<WorkspaceDueKey>>,
        _limit: u16,
    ) -> Result<DuePage<Workspace, WorkspaceDueKey>, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "scoped Workspace discovery is unavailable",
        ))
    }

    async fn claim_workspace_work_in(
        &self,
        _scope: &WorkScope<'_>,
        _candidate: &ScopedCandidate<Workspace>,
        _now: String,
        _lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "scoped Workspace claims are unavailable",
        ))
    }

    /// Carry the persistence adapter's publication context into dependent stores.
    /// The captured claim and monotonic validity remain in WorkAuthority.
    async fn scope_workspace_publication<'a>(
        &'a self,
        work: std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<bool, SandboxStoreError>> + Send + 'a>,
        >,
    ) -> Result<bool, SandboxStoreError> {
        work.await
    }

    /// Exact durable preparation evidence for this admitted Workspace and current parent.
    /// The worker must independently inspect that runtime before publishing Ready.
    async fn prepared_workspace_completion(
        &self,
        _sandbox: &Sandbox,
        _workspace: &Workspace,
    ) -> Result<Option<WorkspacePreparationCompletion>, SandboxStoreError> {
        Ok(None)
    }

    async fn due_workspace_work(
        &self,
        now: &str,
        limit: u16,
    ) -> Result<Vec<WorkspaceId>, SandboxStoreError>;
    /// Discover the next page in ascending due time and Workspace identity.
    async fn due_workspace_work_after(
        &self,
        now: &str,
        _after: Option<&WorkspaceDueKey>,
        limit: u16,
    ) -> Result<WorkspaceDuePage, SandboxStoreError> {
        Ok((self.due_workspace_work(now, limit).await?, None))
    }
    async fn claim_workspace_work(
        &self,
        id: &WorkspaceId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError>;
    /// Keep the original holder/fence and revision; expired authority cannot be
    /// renewed. Durable implementations use server time, not the caller hint.
    async fn renew_workspace_work(
        &self,
        claimed: &Workspace,
        now: &str,
        requested_until: &str,
    ) -> Result<Option<String>, SandboxStoreError>;
    async fn renew_workspace_authority(
        &self,
        _claimed: &Workspace,
        _now: &str,
        _requested_until: &str,
    ) -> Result<Option<super::WorkLeaseGrant>, SandboxStoreError> {
        Err(SandboxStoreError::Conflict)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::{
        InMemorySandboxStore, SandboxStore, WorkspaceAdmissionStore, WorkspaceStore,
    };
    use super::*;
    use crate::profiles::{
        WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileRef, WorkspaceProfileSnapshot,
    };
    use crate::sandbox::lifecycle_test_support::{sandbox, NOW};
    use crate::sandbox::{SandboxHome, WorkspaceSource, WorkspaceWorkState};
    use crate::WorkspaceProfileId;
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

    pub(crate) fn workspace(parent: &Sandbox, profile: WorkspaceProfileRef) -> Workspace {
        Workspace {
            id: WorkspaceId("wks_provisioning".into()),
            sandbox_id: parent.id.clone(),
            owner: parent.owner.clone(),
            origin: WorkspaceOrigin::SandboxProfile { index: 0 },
            profile: WorkspaceProfileSnapshot {
                id: profile.id,
                revision: profile.revision,
                digest: "a".repeat(64),
                content: WorkspaceProfileContent {
                    location: WorkspaceLocation::Directory {
                        name: "project".into(),
                    },
                    name: "project".into(),
                    setup_commands: Vec::new(),
                    agent_profiles: Vec::new(),
                },
            },
            name: "project".into(),
            path: "/home/cma/project".into(),
            source: WorkspaceSource::Empty,
            resolved_commit: None,
            status: WorkspaceStatus::Preparing,
            work: WorkspaceWorkState::new(NOW.into()),
            next_worktree_number: 1,
            created_at: NOW.into(),
            ready_at: None,
            failed: None,
            removed_at: None,
            revision: 1,
        }
    }

    fn bind_home(parent: &mut Sandbox) {
        let mut home = SandboxHome::reserve(
            &parent.id,
            HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "fixture-storage".into(),
                capacity_gib: 64,
                template_name: "fixture".into(),
                template_generation: "fixture-generation".into(),
            },
        )
        .unwrap();
        home.bind(HomeVolumeReceipt {
            native_authority: None,
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "fixture-reference".into(),
            storage_generation: "fixture-generation".into(),
        })
        .unwrap();
        parent.lifecycle.home = Some(Box::new(home));
        parent.lifecycle.runtime_generation_high_water = 1;
    }

    #[test]
    fn provisioning_profile_workspace_requires_its_declared_slot_and_bound_runtime() {
        let mut parent = sandbox();
        parent.status = SandboxStatus::Provisioning;
        parent.origin = SandboxOrigin::Lifecycle {
            operation_id: "create-fixture".into(),
        };
        let profile = WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_provisioning".into()),
            revision: 1,
        };
        parent
            .profile
            .content
            .workspace_profiles
            .push(profile.clone());
        let mut workspace = workspace(&parent, profile);
        assert!(!workspace.profile_bootstrap_is_ready(&parent));
        bind_home(&mut parent);
        let binding = parent.runtime.as_mut().unwrap();
        binding.provision_generation = Some(1);
        binding.boot_id = Some("b".repeat(32));
        assert!(workspace.profile_bootstrap_is_ready(&parent));
        let mut ordinary = parent.clone();
        ordinary.origin = SandboxOrigin::Manual;
        assert!(workspace.profile_bootstrap_is_ready(&ordinary));
        ordinary.credential.delivered = false;
        assert!(!workspace.profile_bootstrap_is_ready(&ordinary));
        parent.credential.delivered = false;
        assert!(!workspace.profile_bootstrap_is_ready(&parent));
        parent.credential.delivered = true;
        parent.lifecycle.runtime_generation_high_water = 2;
        assert!(!workspace.profile_bootstrap_is_ready(&parent));
        parent.lifecycle.runtime_generation_high_water = 1;
        workspace.origin = WorkspaceOrigin::SandboxProfile { index: 1 };
        assert!(!workspace.profile_bootstrap_is_ready(&parent));
        workspace.origin = WorkspaceOrigin::Manual;
        assert!(!workspace.profile_bootstrap_is_ready(&parent));
    }

    #[tokio::test]
    async fn paused_workspace_removal_records_one_incarnation() {
        let store = InMemorySandboxStore::default();
        let mut parent = sandbox();
        bind_home(&mut parent);
        parent.status = SandboxStatus::Paused;
        parent.runtime = None;
        parent.revision = 1;
        let original = workspace(
            &parent,
            WorkspaceProfileRef {
                id: WorkspaceProfileId("wkp_offline".into()),
                revision: 1,
            },
        );
        store.create_sandbox(parent.clone()).await.unwrap();
        store.create_workspace(original.clone()).await.unwrap();
        let removed = store
            .begin_workspace_removal(&original.id, &original.owner, NOW.into())
            .await
            .unwrap();
        assert_eq!(removed.status, WorkspaceStatus::Removed);
        assert_eq!(
            store
                .begin_workspace_removal(&original.id, &original.owner, NOW.into())
                .await
                .unwrap(),
            removed
        );
        assert_eq!(
            store.pending_workspace_removal_paths(&parent).unwrap(),
            vec![(original.id.to_string(), original.path)]
        );
    }
}
