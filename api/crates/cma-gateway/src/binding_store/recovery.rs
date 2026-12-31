//! Retain the first observed recovery hierarchy across confirmed transaction aborts.
use crate::rules::binding_fence_rules::{
    preparation_authority_matches, preparation_parent_fence, sandbox_recovery_plan,
    workspace_recovery_plan, PreparationAuthority, RecoveryAgentProfile, RecoveryCredential,
    RecoveryPlan, RecoveryRuntime, SandboxRecoveryAuthority, WorkspaceRecoveryAuthority,
};
use cma_core_store::binding_version::integer;
use layer2_core::{
    profiles::{WorkspaceLocation, WorkspaceProfileSnapshot},
    sandbox::{
        binding::{BindingPreparationIntent, ProviderBinding},
        store::SandboxStoreError,
        RuntimeBinding, Sandbox, SandboxCredentialAuthority, Workspace, WorkspaceOrigin,
        WorkspaceSource,
    },
    CoreError,
};
use mongodb::bson::{doc, Bson, Document};

/// Check that preparation still names the originally admitted binding authority.
// formal: core — Project the exact Layer 2 binding and preparation identity fields into the checked comparison. | rules::binding_fence_rules::preparation_authority_matches
pub fn preparation_matches_binding(
    binding: &ProviderBinding,
    intent: &BindingPreparationIntent,
) -> bool {
    preparation_authority_matches(
        PreparationAuthority {
            owner: binding.owner.as_str(),
            manager: binding.manager.as_str(),
            generation: binding.generation,
            revision: binding.revision,
        },
        PreparationAuthority {
            owner: intent.owner.as_str(),
            manager: intent.manager.as_str(),
            generation: intent.generation,
            revision: intent.binding_revision,
        },
    )
}

/// Keep the caller's schema predicate and exclude cleanup reservations on each parent.
// formal: blocked — Produce the exact revision-fenced parent update. | mongodb::bson::doc! | rules::binding_fence_rules::preparation_parent_fence proves the identity, revision, both cleanup absences and the increment. The signed BSON converter checks the range. The wrapper copies the caller's original schema predicate. | binding_documents::binding_preparation_pins_authority_and_parent_fences
pub fn preparation_parent_documents(
    id: &str,
    revision: u64,
    schema_version: Bson,
) -> Result<(Document, Document), SandboxStoreError> {
    let fence = preparation_parent_fence(id, revision);
    Ok((
        doc! {
            "_id": fence.id, "revision": integer(fence.revision)?,
            "document_schema_version": schema_version,
            "channel_reuse_cleanup_execution": {"$exists": fence.channel_reuse_cleanup_exists},
            "owned_workspace_cleanup_admission_v1": {"$exists": fence.workspace_cleanup_admission_exists},
        },
        doc! {"$inc": {"binding_preparation_fence": fence.increment}},
    ))
}

struct RecoverySandbox {
    runtime: Option<RuntimeBinding>,
    runtime_generation_high_water: u64,
    credential: Option<SandboxCredentialAuthority>,
}

impl RecoverySandbox {
    // formal: no decision — Borrow the complete saved runtime and credential authority fields.
    fn authority(&self) -> SandboxRecoveryAuthority<'_> {
        SandboxRecoveryAuthority {
            runtime: self.runtime.as_ref().map(|runtime| RecoveryRuntime {
                boot_id: runtime.boot_id.as_deref(),
                id: &runtime.runtime_id,
                version: &runtime.runtime_version,
                provision_generation: runtime.provision_generation,
                bound_at: &runtime.bound_at,
            }),
            generation_high_water: self.runtime_generation_high_water,
            credential: self.credential.as_ref().map(|value| RecoveryCredential {
                generation: value.generation,
                key_id: &value.provider_key_id,
                state_version: value.provider_state_version,
                issued_at: &value.issued_at,
                expires_at: &value.expires_at,
                grant_fingerprint: &value.grant_fingerprint,
            }),
        }
    }
}

struct RecoveryWorkspace {
    origin: WorkspaceOrigin,
    profile: WorkspaceProfileSnapshot,
    path: String,
    source: WorkspaceSource,
    resolved_commit: Option<String>,
}

#[derive(Default)]
pub struct RecoveryParents {
    sandbox: Option<RecoverySandbox>,
    workspace: Option<RecoveryWorkspace>,
}

struct WorkspaceAuthorityFields<'a> {
    workspace: &'a RecoveryWorkspace,
    origin: [Option<&'a str>; 2],
    origin_index: Option<u16>,
    profile_location: [Option<&'a str>; 4],
    source: [Option<&'a str>; 4],
    setup_commands: Vec<Option<&'a str>>,
    agent_profiles: Vec<RecoveryAgentProfile<'a>>,
}

impl<'a> WorkspaceAuthorityFields<'a> {
    // formal: core — Project exhaustive Layer 2 variant tags and exact retained fields. Compare the projected values inside workspace_recovery_plan. | rules::binding_fence_rules::workspace_recovery_plan
    fn from_workspace(workspace: &'a RecoveryWorkspace) -> Self {
        let (origin, origin_index) = match &workspace.origin {
            WorkspaceOrigin::Manual => ([Some("manual"), None], None),
            WorkspaceOrigin::SandboxProfile { index } => {
                ([Some("sandbox_profile"), None], Some(*index))
            }
            WorkspaceOrigin::Trigger { launch_id } => {
                ([Some("trigger"), Some(launch_id.as_str())], None)
            }
            WorkspaceOrigin::Lifecycle { operation_id } => {
                ([Some("lifecycle"), Some(operation_id.as_str())], None)
            }
        };
        let profile_location = match &workspace.profile.content.location {
            WorkspaceLocation::RepositorySnapshot {
                url,
                reference,
                connection_id,
            } => [
                Some("snapshot"),
                Some(url.as_str()),
                reference.as_deref(),
                connection_id.as_deref(),
            ],
            WorkspaceLocation::PublicRepositorySnapshot {
                url,
                commit,
                operation_id,
            } => [
                Some("public_snapshot"),
                Some(url.as_str()),
                Some(commit.as_str()),
                Some(operation_id.as_str()),
            ],
            WorkspaceLocation::GitRepository { url, reference } => {
                [Some("git"), Some(url.as_str()), reference.as_deref(), None]
            }
            WorkspaceLocation::Directory { name } => {
                [Some("directory"), Some(name.as_str()), None, None]
            }
        };
        let source = match &workspace.source {
            WorkspaceSource::RepositorySnapshot {
                url,
                reference,
                source_commit,
            } => [
                Some("snapshot"),
                Some(url.as_str()),
                reference.as_deref(),
                source_commit.as_deref(),
            ],
            WorkspaceSource::PublicRepositorySnapshot {
                url,
                commit,
                source_commit,
            } => [
                Some("public_snapshot"),
                Some(url.as_str()),
                Some(commit.as_str()),
                source_commit.as_deref(),
            ],
            WorkspaceSource::GitRepository { url, reference } => {
                [Some("git"), Some(url.as_str()), reference.as_deref(), None]
            }
            WorkspaceSource::Empty => [Some("empty"), None, None, None],
        };
        Self {
            workspace,
            origin,
            origin_index,
            profile_location,
            source,
            setup_commands: workspace
                .profile
                .content
                .setup_commands
                .iter()
                .map(|command| Some(command.as_str()))
                .collect(),
            agent_profiles: workspace
                .profile
                .content
                .agent_profiles
                .iter()
                .map(|profile| RecoveryAgentProfile {
                    id: profile.id.as_str(),
                    revision: profile.revision,
                })
                .collect(),
        }
    }

    // formal: no decision — Borrow the authority fields by name for the exact comparison.
    fn authority(&self) -> WorkspaceRecoveryAuthority<'_> {
        let workspace = self.workspace;
        WorkspaceRecoveryAuthority {
            origin: &self.origin,
            origin_index: self.origin_index,
            profile_id: workspace.profile.id.as_str(),
            profile_revision: workspace.profile.revision,
            profile_digest: &workspace.profile.digest,
            profile_name: &workspace.profile.content.name,
            profile_location: &self.profile_location,
            setup_commands: &self.setup_commands,
            agent_profiles: &self.agent_profiles,
            path: &workspace.path,
            source: &self.source,
            resolved_commit: workspace.resolved_commit.as_deref(),
        }
    }
}

impl RecoveryParents {
    // formal: core — Observe Layer 2's runtime and credential with the generation floor. Apply the plan to capture, keep or refuse. | rules::binding_fence_rules::sandbox_recovery_plan
    pub fn observe_sandbox(&mut self, sandbox: &Sandbox) -> Result<(), CoreError> {
        let observed = RecoverySandbox {
            runtime: sandbox.runtime.clone(),
            runtime_generation_high_water: sandbox.lifecycle.runtime_generation_high_water,
            credential: sandbox.credential.current.clone(),
        };
        match sandbox_recovery_plan(
            self.sandbox.as_ref().map(RecoverySandbox::authority),
            observed.authority(),
        ) {
            RecoveryPlan::Capture => self.sandbox = Some(observed),
            RecoveryPlan::Keep => (),
            RecoveryPlan::Refuse => return Err(conflict()),
        }
        Ok(())
    }

    // formal: core — Supply the complete Layer 2 Workspace authority and apply the capture, keep or refusal plan. | rules::binding_fence_rules::workspace_recovery_plan
    pub fn observe_workspace(&mut self, workspace: &Workspace) -> Result<(), CoreError> {
        let observed = RecoveryWorkspace {
            origin: workspace.origin.clone(),
            profile: workspace.profile.clone(),
            path: workspace.path.clone(),
            source: workspace.source.clone(),
            resolved_commit: workspace.resolved_commit.clone(),
        };
        let plan = {
            let prior = self
                .workspace
                .as_ref()
                .map(WorkspaceAuthorityFields::from_workspace);
            let observed = WorkspaceAuthorityFields::from_workspace(&observed);
            workspace_recovery_plan(
                prior.as_ref().map(WorkspaceAuthorityFields::authority),
                observed.authority(),
            )
        };
        match plan {
            RecoveryPlan::Capture => self.workspace = Some(observed),
            RecoveryPlan::Keep => (),
            RecoveryPlan::Refuse => return Err(conflict()),
        }
        Ok(())
    }
}

// formal: no decision — Construct the fixed retained recovery authority refusal.
pub fn conflict() -> CoreError {
    CoreError::InvalidState("binding recovery authority changed or is busy".into())
}
