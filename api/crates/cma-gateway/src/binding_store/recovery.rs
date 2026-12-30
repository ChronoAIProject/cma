//! Retain the first observed recovery hierarchy across confirmed transaction aborts.
use crate::rules::binding_fence_rules::{recovery_observation, RecoveryObservation};
use layer2_core::{
    profiles::WorkspaceProfileSnapshot,
    sandbox::{
        RuntimeBinding, Sandbox, SandboxCredentialAuthority, Workspace, WorkspaceOrigin,
        WorkspaceSource,
    },
    CoreError,
};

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

// Proof open — Prove the retained first observation and exact mismatch refusal.
fn retain_authority<T: Eq>(original: &mut Option<T>, observed: T) -> Result<(), CoreError> {
    let matches_prior = original.as_ref().map(|retained| retained == &observed);
    match recovery_observation(matches_prior) {
        RecoveryObservation::Capture => *original = Some(observed),
        RecoveryObservation::Keep => {}
        RecoveryObservation::Refuse => return Err(conflict()),
    }
    Ok(())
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
