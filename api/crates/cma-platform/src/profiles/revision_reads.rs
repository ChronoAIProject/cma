//! Decode immutable profile revisions and check their stored query fields.

use layer2_core::profiles::{
    content_digest, AgentProfileRevision, ProfileStoreError, SandboxProfileRevision,
    WorkspaceProfileRevision,
};
use mongodb::bson::Document;

use crate::store::sandbox_mongo::{i64_field_matches, string_field_matches};

pub(in crate::store) fn read_agent_revision(
    document: &Document,
    decode_record: fn(&Document) -> Result<AgentProfileRevision, ProfileStoreError>,
) -> Result<AgentProfileRevision, ProfileStoreError> {
    let revision: AgentProfileRevision = decode_record(document)?;
    let digest = content_digest(&revision.content)?;
    if !string_field_matches(document, "profile_id", revision.profile_id.as_str())
        || !i64_field_matches(document, "revision", i64::from(revision.revision))
        || digest != revision.digest
    {
        return Err(ProfileStoreError::Corrupt(
            "agent profile revision fields or digest disagree".into(),
        ));
    }
    Ok(revision)
}

pub(in crate::store) fn read_workspace_revision(
    document: &Document,
    decode_record: fn(&Document) -> Result<WorkspaceProfileRevision, ProfileStoreError>,
) -> Result<WorkspaceProfileRevision, ProfileStoreError> {
    let revision: WorkspaceProfileRevision = decode_record(document)?;
    let digest = content_digest(&revision.content)?;
    if !string_field_matches(document, "profile_id", revision.profile_id.as_str())
        || !i64_field_matches(document, "revision", i64::from(revision.revision))
        || digest != revision.digest
    {
        return Err(ProfileStoreError::Corrupt(
            "workspace profile revision fields or digest disagree".into(),
        ));
    }
    Ok(revision)
}

pub(in crate::store) fn read_sandbox_revision(
    document: &Document,
    decode_record: fn(&Document) -> Result<SandboxProfileRevision, ProfileStoreError>,
) -> Result<SandboxProfileRevision, ProfileStoreError> {
    let revision: SandboxProfileRevision = decode_record(document)?;
    let digest = content_digest(&revision.content)?;
    if !string_field_matches(document, "profile_id", revision.profile_id.as_str())
        || !i64_field_matches(document, "revision", i64::from(revision.revision))
        || digest != revision.digest
    {
        return Err(ProfileStoreError::Corrupt(
            "sandbox profile revision fields or digest disagree".into(),
        ));
    }
    Ok(revision)
}
