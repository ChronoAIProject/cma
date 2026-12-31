use super::{resource_corrupt, LaunchResourceError};
use crate::rules::{valid_frozen_profile_digests, worker_profile_digest_matches};
use layer2_core::profiles::{
    content_digest, AgentProfileRevision, SandboxProfileRevision, WorkspaceProfileRevision,
};

// formal: core — Compare library-produced profile digests and convert the four observations to the typed corruption refusal. | rules::valid_frozen_profile_digests
pub(super) fn validate_profile_digests(
    sandbox: &SandboxProfileRevision,
    nested: &[WorkspaceProfileRevision],
    workspace: &WorkspaceProfileRevision,
    agent: &AgentProfileRevision,
) -> Result<(), LaunchResourceError> {
    let sandbox_valid = worker_profile_digest_matches(
        &sandbox.digest,
        content_digest(&sandbox.content).ok().as_deref(),
    );
    let nested_valid = nested.iter().all(|revision| {
        worker_profile_digest_matches(
            &revision.digest,
            content_digest(&revision.content).ok().as_deref(),
        )
    });
    let workspace_valid = worker_profile_digest_matches(
        &workspace.digest,
        content_digest(&workspace.content).ok().as_deref(),
    );
    let agent_valid = worker_profile_digest_matches(
        &agent.digest,
        content_digest(&agent.content).ok().as_deref(),
    );
    if valid_frozen_profile_digests(sandbox_valid, nested_valid, workspace_valid, agent_valid) {
        Ok(())
    } else {
        Err(resource_corrupt())
    }
}
