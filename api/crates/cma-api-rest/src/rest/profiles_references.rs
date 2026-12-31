use layer2_core::profiles::{references, AgentProfileRef, WorkspaceProfileRef};
use layer2_core::{SandboxProfileId, SubjectId, WorkspaceProfileId};

use super::profiles::ProfilesState;
use super::profiles_problem::ProfileProblem;
use crate::marketplace_profile_rules::{
    profile_first_invalid_reference, reference_path, ReferencePath,
};

// formal: core — Reject the exact first malformed reference before the original store validation. | marketplace_profile_rules::profile_first_invalid_reference
pub(super) async fn validate_agent_references(
    state: &ProfilesState,
    owner: &SubjectId,
    parent: Option<&WorkspaceProfileId>,
    references: &[AgentProfileRef],
) -> Result<(), ProfileProblem> {
    let inputs: Vec<_> = references
        .iter()
        .map(|entry| (entry.id.as_str().as_bytes(), entry.revision))
        .collect();
    if let Some(index) = profile_first_invalid_reference(
        &inputs,
        b"agp_",
        layer2_core::DEFAULT_AGENT_PROFILE_ID.as_bytes(),
    ) {
        return Err(ProfileProblem::ReferenceInvalid {
            path: format!("content.agent_profiles[{index}]"),
        });
    }
    references::validate_agent_references(
        state.agents.as_ref(),
        state.workspaces.as_ref(),
        owner,
        parent,
        references,
    )
    .await
    .map_err(|error| reference_problem(error, "content.agent_profiles"))
}

// formal: core — Reject the exact first malformed reference before the original store validation. | marketplace_profile_rules::profile_first_invalid_reference
pub(super) async fn validate_workspace_references(
    state: &ProfilesState,
    owner: &SubjectId,
    parent: Option<&SandboxProfileId>,
    references: &[WorkspaceProfileRef],
) -> Result<(), ProfileProblem> {
    let inputs: Vec<_> = references
        .iter()
        .map(|entry| (entry.id.as_str().as_bytes(), entry.revision))
        .collect();
    if let Some(index) = profile_first_invalid_reference(
        &inputs,
        b"wkp_",
        layer2_core::DEFAULT_WORKSPACE_PROFILE_ID.as_bytes(),
    ) {
        return Err(ProfileProblem::ReferenceInvalid {
            path: format!("content.workspace_profiles[{index}]"),
        });
    }
    references::validate_workspace_references(
        state.workspaces.as_ref(),
        state.sandboxes.as_ref(),
        owner,
        parent,
        references,
    )
    .await
    .map_err(|error| reference_problem(error, "content.workspace_profiles"))
}

// formal: core — Keep the reported field and optional original index. | marketplace_profile_rules::reference_path
fn reference_problem(error: references::ReferenceValidationError, field: &str) -> ProfileProblem {
    let path = match reference_path(field, error.index) {
        ReferencePath::Field(field) => field.to_owned(),
        ReferencePath::Indexed(field, index) => format!("{field}[{index}]"),
    };
    ProfileProblem::from_store(error.error, &path)
}
