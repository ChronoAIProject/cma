//! Retain the first observed recovery hierarchy across confirmed transaction aborts.
use crate::binding_documents::integer;
use crate::rules::binding_fence_rules::{
    preparation_authority_matches, preparation_parent_fence, retain_recovery_authority,
    PreparationAuthority,
};
use layer2_core::{
    profiles::WorkspaceProfileSnapshot,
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

#[derive(PartialEq, Eq)]
struct RecoverySandbox {
    runtime: Option<RuntimeBinding>,
    runtime_generation_high_water: u64,
    credential: Option<SandboxCredentialAuthority>,
}

#[derive(PartialEq, Eq)]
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

// formal: core — Compare the typed projections with Rust Eq before applying the verified retention transition. | rules::binding_fence_rules::retain_recovery_authority
fn retain_authority<T: Eq>(original: &mut Option<T>, observed: T) -> Result<(), CoreError> {
    let matches_prior = original
        .as_ref()
        .is_some_and(|retained| retained == &observed);
    retain_recovery_authority(original, observed, matches_prior)
        .map_err(|reason| CoreError::InvalidState(reason.into()))
}

impl RecoveryParents {
    // Proof open — Bind the actual Sandbox runtime, generation and credential to the first observation.
    pub fn observe_sandbox(&mut self, sandbox: &Sandbox) -> Result<(), CoreError> {
        retain_authority(
            &mut self.sandbox,
            RecoverySandbox {
                runtime: sandbox.runtime.clone(),
                runtime_generation_high_water: sandbox.lifecycle.runtime_generation_high_water,
                credential: sandbox.credential.current.clone(),
            },
        )
    }

    // Proof open — Bind the actual Workspace origin, pinned profile, path, source and commit to the first observation.
    pub fn observe_workspace(&mut self, workspace: &Workspace) -> Result<(), CoreError> {
        retain_authority(
            &mut self.workspace,
            RecoveryWorkspace {
                origin: workspace.origin.clone(),
                profile: workspace.profile.clone(),
                path: workspace.path.clone(),
                source: workspace.source.clone(),
                resolved_commit: workspace.resolved_commit.clone(),
            },
        )
    }
}

// formal: no decision — Construct the fixed retained recovery authority refusal.
pub fn conflict() -> CoreError {
    CoreError::InvalidState("binding recovery authority changed or is busy".into())
}
