//! Decode immutable profile revisions and check their stored query fields.

use super::{
    content_digest, AgentProfileRevision, ProfileStoreError, SandboxProfileRevision,
    WorkspaceProfileRevision,
};
use mongodb::bson::Document;

use crate::rules::profile_revision_row_matches;

// formal: core — Decode the typed revision and compare both BSON query fields and the existing content digest. | rules::profile_revision_row_matches
pub fn read_agent_revision(
    document: &Document,
    decode_record: fn(&Document) -> Result<AgentProfileRevision, ProfileStoreError>,
) -> Result<AgentProfileRevision, ProfileStoreError> {
    let revision: AgentProfileRevision = decode_record(document)?;
    let digest = content_digest(&revision.content)?;
    if !profile_revision_row_matches(
        document.get_str("profile_id").ok(),
        document.get_i64("revision").ok(),
        revision.profile_id.as_str(),
        revision.revision,
        &digest,
        &revision.digest,
    ) {
        return Err(ProfileStoreError::Corrupt(
            "agent profile revision fields or digest disagree".into(),
        ));
    }
    Ok(revision)
}

// formal: core — Decode the typed revision and compare both BSON query fields and the existing content digest. | rules::profile_revision_row_matches
pub fn read_workspace_revision(
    document: &Document,
    decode_record: fn(&Document) -> Result<WorkspaceProfileRevision, ProfileStoreError>,
) -> Result<WorkspaceProfileRevision, ProfileStoreError> {
    let revision: WorkspaceProfileRevision = decode_record(document)?;
    let digest = content_digest(&revision.content)?;
    if !profile_revision_row_matches(
        document.get_str("profile_id").ok(),
        document.get_i64("revision").ok(),
        revision.profile_id.as_str(),
        revision.revision,
        &digest,
        &revision.digest,
    ) {
        return Err(ProfileStoreError::Corrupt(
            "workspace profile revision fields or digest disagree".into(),
        ));
    }
    Ok(revision)
}

// formal: core — Decode the typed revision and compare both BSON query fields and the existing content digest. | rules::profile_revision_row_matches
pub fn read_sandbox_revision(
    document: &Document,
    decode_record: fn(&Document) -> Result<SandboxProfileRevision, ProfileStoreError>,
) -> Result<SandboxProfileRevision, ProfileStoreError> {
    let revision: SandboxProfileRevision = decode_record(document)?;
    let digest = content_digest(&revision.content)?;
    if !profile_revision_row_matches(
        document.get_str("profile_id").ok(),
        document.get_i64("revision").ok(),
        revision.profile_id.as_str(),
        revision.revision,
        &digest,
        &revision.digest,
    ) {
        return Err(ProfileStoreError::Corrupt(
            "sandbox profile revision fields or digest disagree".into(),
        ));
    }
    Ok(revision)
}
