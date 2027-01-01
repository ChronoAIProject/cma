//! Integrity checks for retained Agent artifact metadata and bytes.

use cma_types::AgentId;

use crate::agent_artifact_policy::ArtifactBindingView;
use crate::agent_artifact_requests::{decode_artifact_upload, AgentArtifactMetadata};
use crate::deliverable_reference_rules::{
    artifact_media, artifact_name, artifact_size, valid_artifact_id,
};
use crate::document_artifacts::{digest, DocumentError};
use crate::rules::digest_bytes;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_artifact_records_spec.rs");

/// Preserve store errors and absence. Only a returned record supplies metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        artifact_metadata_projection_ready(
            observed,
            project,
        ),
    ensures project_artifact_metadata_result(observed, project, result)
))]
pub fn project_artifact_metadata<T, M, E, F: FnOnce(T) -> M>(
    observed: Result<Option<T>, E>,
    project: F,
) -> Result<Option<M>, E> {
    match observed {
        Err(error) => Err(error),
        Ok(None) => Ok(None),
        Ok(Some(record)) => Ok(Some(project(record))),
    }
}

/// The tag is checked against `ResourceCapability::ManageSharing` in the audit adapter.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const MANAGE_SHARING_CAPABILITY_TAG: isize = 9;

/// Comparisons between structurally validated audit evidence and the retained artifact.
/// These observations carry historical evidence and confer no live authority.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ArtifactAuditBinding {
    pub agent_matches: bool,
    pub owner_matches: bool,
    pub sandbox_matches: bool,
    pub sandbox_created_at_matches: bool,
    pub manages_sharing: bool,
    pub captured_at_matches: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArtifactAuditView<'a> {
    pub target_agent: Option<&'a str>,
    pub owner: (bool, &'a str),
    pub sandbox: (&'a str, &'a str),
    pub captured_at: &'a str,
    pub capability: isize,
}

/// Bind the historical audit to the exact owner, Agent and publication time.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observe_artifact_audit_result(audit, binding, created_at, result)
))]
pub fn observe_artifact_audit(
    audit: ArtifactAuditView<'_>,
    binding: ArtifactBindingView<'_>,
    created_at: &str,
) -> ArtifactAuditBinding {
    let agent_matches = match audit.target_agent {
        Some(agent) => agent == binding.agent.0,
        None => false,
    };
    ArtifactAuditBinding {
        agent_matches,
        owner_matches: audit.owner.0 == binding.owner.0 && audit.owner.1 == binding.owner.1,
        sandbox_matches: audit.sandbox.0 == binding.sandbox.0,
        sandbox_created_at_matches: audit.sandbox.1 == binding.sandbox.1,
        manages_sharing: audit.capability == MANAGE_SHARING_CAPABILITY_TAG,
        captured_at_matches: audit.captured_at == created_at,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArtifactIdentity<'a> {
    pub id: &'a str,
    pub agent_id: &'a str,
    pub bound_agent_id: &'a str,
    pub size_bytes: u64,
    pub sha256: &'a str,
}

impl<'a> ArtifactIdentity<'a> {
    // formal: no decision — Borrow the indexed identity fields and the Agent from the retained binding.
    fn from_metadata(metadata: &'a AgentArtifactMetadata, bound_agent: &'a AgentId) -> Self {
        Self {
            id: &metadata.id,
            agent_id: metadata.agent_id.as_str(),
            bound_agent_id: bound_agent.as_str(),
            size_bytes: metadata.size_bytes,
            sha256: &metadata.sha256,
        }
    }
}

/// Validate metadata read by the paging projection without loading artifact bytes.
// formal: blocked — The RFC 3339 decoder supplies timestamp validity. artifact_name and artifact_media check the stored fields, and artifact_metadata_integrity checks retained custody. | agent_artifact_records_boundary::retained_pages_require_every_audit_dimension
pub fn validate_artifact_metadata(
    metadata: &AgentArtifactMetadata,
    bound_agent: &AgentId,
    audit: ArtifactAuditBinding,
) -> Result<(), DocumentError> {
    let identity = ArtifactIdentity::from_metadata(metadata, bound_agent);
    let timestamp_valid = crate::seconds_from_rfc3339(&metadata.created_at).is_some();
    let name_valid = artifact_name(&metadata.name);
    let media_valid = artifact_media(&metadata.media_type);
    artifact_metadata_integrity(identity, name_valid, media_valid, timestamp_valid, audit)
}

/// Decode a stored publication and bind the bytes to its metadata and retained audit.
// formal: blocked — The Base64 decoder, SHA-256 and RFC 3339 decoder supply the bytes, digest and timestamp facts. artifact_content_integrity checks retained custody and the exact decoded length and digest. | agent_artifact_records_boundary::retained_download_requires_exact_bytes_but_listing_uses_metadata
pub fn decode_stored_artifact(
    metadata: &AgentArtifactMetadata,
    bound_agent: &AgentId,
    content_base64: &str,
    audit: ArtifactAuditBinding,
) -> Result<Vec<u8>, DocumentError> {
    let bytes = decode_artifact_upload(&metadata.name, &metadata.media_type, content_base64)
        .map_err(|_| DocumentError::Corrupt)?;
    let identity = ArtifactIdentity::from_metadata(metadata, bound_agent);
    let timestamp_valid = crate::seconds_from_rfc3339(&metadata.created_at).is_some();
    artifact_content_integrity(
        identity,
        bytes.len() as u64,
        &digest(&bytes),
        timestamp_valid,
        audit,
    )?;
    Ok(bytes)
}

/// Rule — Every retained audit dimension must agree with the binding and publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_audit_binding_result(audit, result)))]
pub fn artifact_audit_binding(audit: ArtifactAuditBinding) -> bool {
    audit.agent_matches
        && audit.owner_matches
        && audit.sandbox_matches
        && audit.sandbox_created_at_matches
        && audit.manages_sharing
        && audit.captured_at_matches
}

/// Rule — Projected metadata must identify the bound Agent and describe a bounded artifact under its retained authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_metadata_integrity_result(identity, name_valid, media_valid, timestamp_valid, audit, result)))]
pub fn artifact_metadata_integrity(
    identity: ArtifactIdentity<'_>,
    name_valid: bool,
    media_valid: bool,
    timestamp_valid: bool,
    audit: ArtifactAuditBinding,
) -> Result<(), DocumentError> {
    if valid_artifact_id(identity.id)
        && identity.agent_id == identity.bound_agent_id
        && artifact_size(identity.size_bytes)
        && digest_bytes(identity.sha256.as_bytes())
        && timestamp_valid
        && name_valid
        && media_valid
        && artifact_audit_binding(audit)
    {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// Rule — Downloaded bytes must match the recorded length and digest, the bound Agent and the historical authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_content_integrity_result(identity, decoded_size, computed_sha256, timestamp_valid, audit, result)))]
pub fn artifact_content_integrity(
    identity: ArtifactIdentity<'_>,
    decoded_size: u64,
    computed_sha256: &str,
    timestamp_valid: bool,
    audit: ArtifactAuditBinding,
) -> Result<(), DocumentError> {
    if valid_artifact_id(identity.id)
        && identity.agent_id == identity.bound_agent_id
        && identity.size_bytes == decoded_size
        && identity.sha256 == computed_sha256
        && timestamp_valid
        && artifact_audit_binding(audit)
    {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}
