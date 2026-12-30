use super::store::{ProfileStoreError, WorkspaceProfileStore};
use super::{
    content_digest, AgentProfile, AgentProfileRef, AgentProfileRevision, SandboxProfile,
    SandboxProfileRef, SandboxProfileRevision, WorkspaceProfile, WorkspaceProfileRef,
    WorkspaceProfileRevision,
};
use crate::ids::SubjectId;
use crate::rules::{profile_query_fields_match, profile_revision_row_matches, ProfileQueryValue};

// formal: core — Check the supplied aggregate identity against its exact profile reference. | rules::profile_query_fields_match
pub fn validate_agent_profile(
    reference: &AgentProfileRef,
    profile: &AgentProfile,
) -> Result<(), ProfileStoreError> {
    let actual = ProfileQueryValue::Text(profile.id.as_str());
    let expected = ProfileQueryValue::Text(reference.id.as_str());
    if !profile_query_fields_match(&[(Some(actual), expected)]) {
        return Err(corrupt_dependency(
            "agent profile aggregate identity does not match",
        ));
    }
    Ok(())
}

// formal: core — Compare the typed reference and immutable record against the recomputed content digest. | rules::profile_revision_row_matches
pub fn validate_agent_revision(
    reference: &AgentProfileRef,
    revision: &AgentProfileRevision,
) -> Result<(), ProfileStoreError> {
    let digest = content_digest(&revision.content)
        .map_err(|error| corrupt_dependency(&error.to_string()))?;
    if !profile_revision_row_matches(
        Some(revision.profile_id.as_str()),
        Some(i64::from(revision.revision)),
        reference.id.as_str(),
        reference.revision,
        &digest,
        &revision.digest,
    ) {
        return Err(corrupt_dependency(
            "agent profile revision identity or digest does not match",
        ));
    }
    revision.content.validate().map_err(|error| {
        corrupt_dependency(&format!(
            "agent profile revision content is invalid: {error}"
        ))
    })?;
    Ok(())
}

// formal: core — Check the supplied aggregate identity against its exact profile reference. | rules::profile_query_fields_match
pub fn validate_sandbox_profile(
    reference: &SandboxProfileRef,
    profile: &SandboxProfile,
) -> Result<(), ProfileStoreError> {
    let actual = ProfileQueryValue::Text(profile.id.as_str());
    let expected = ProfileQueryValue::Text(reference.id.as_str());
    if !profile_query_fields_match(&[(Some(actual), expected)]) {
        return Err(corrupt_dependency(
            "sandbox profile aggregate identity does not match",
        ));
    }
    Ok(())
}

// formal: core — Compare the typed reference and immutable record against the recomputed content digest. | rules::profile_revision_row_matches
pub fn validate_sandbox_revision(
    reference: &SandboxProfileRef,
    revision: &SandboxProfileRevision,
) -> Result<(), ProfileStoreError> {
    let digest = content_digest(&revision.content)
        .map_err(|error| corrupt_dependency(&error.to_string()))?;
    if !profile_revision_row_matches(
        Some(revision.profile_id.as_str()),
        Some(i64::from(revision.revision)),
        reference.id.as_str(),
        reference.revision,
        &digest,
        &revision.digest,
    ) {
        return Err(corrupt_dependency(
            "sandbox profile revision identity or digest does not match",
        ));
    }
    Ok(())
}

// formal: core — Check the supplied aggregate identity against its exact profile reference. | rules::profile_query_fields_match
pub fn validate_workspace_profile(
    reference: &WorkspaceProfileRef,
    profile: &WorkspaceProfile,
) -> Result<(), ProfileStoreError> {
    let actual = ProfileQueryValue::Text(profile.id.as_str());
    let expected = ProfileQueryValue::Text(reference.id.as_str());
    if !profile_query_fields_match(&[(Some(actual), expected)]) {
        return Err(corrupt_dependency(
            "workspace profile aggregate identity does not match",
        ));
    }
    Ok(())
}

// formal: core — Compare the typed reference and immutable record against the recomputed content digest. | rules::profile_revision_row_matches
pub fn validate_workspace_revision(
    reference: &WorkspaceProfileRef,
    revision: &WorkspaceProfileRevision,
) -> Result<(), ProfileStoreError> {
    let digest = content_digest(&revision.content)
        .map_err(|error| corrupt_dependency(&error.to_string()))?;
    if !profile_revision_row_matches(
        Some(revision.profile_id.as_str()),
        Some(i64::from(revision.revision)),
        reference.id.as_str(),
        reference.revision,
        &digest,
        &revision.digest,
    ) {
        return Err(corrupt_dependency(
            "workspace profile revision identity or digest does not match",
        ));
    }
    revision.content.validate().map_err(|error| {
        corrupt_dependency(&format!(
            "workspace profile revision content is invalid: {error}"
        ))
    })?;
    Ok(())
}

// Open proof — Compare the typed owner and setup command list after both profile reads and validation.
pub async fn foreign_workspace_setups(
    profiles: &dyn WorkspaceProfileStore,
    references: &[WorkspaceProfileRef],
    consumer: &SubjectId,
) -> Result<Vec<WorkspaceProfileRevision>, ProfileStoreError> {
    let mut unsafe_revisions = Vec::new();
    for reference in references {
        let profile = profiles
            .workspace_profile(&reference.id)
            .await?
            .ok_or_else(|| corrupt_dependency("workspace profile is missing"))?;
        validate_workspace_profile(reference, &profile)?;
        let revision = profiles
            .workspace_profile_revision(&reference.id, reference.revision)
            .await?
            .ok_or_else(|| corrupt_dependency("workspace profile revision is missing"))?;
        validate_workspace_revision(reference, &revision)?;
        if profile.owner != *consumer && !revision.content.setup_commands.is_empty() {
            unsafe_revisions.push(revision);
        }
    }
    Ok(unsafe_revisions)
}

// formal: no decision — Prefix the supplied corruption detail and construct the store error.
fn corrupt_dependency(detail: &str) -> ProfileStoreError {
    ProfileStoreError::Corrupt(format!("referenced {detail}"))
}
