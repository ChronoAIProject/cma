use crate::deliverable_reference_rules::artifact_id_result;
use crate::rules::digest_bytes_result;

verus! {

#[verifier::prophetic]
pub open spec fn project_artifact_metadata_result<T, M, E, F: FnOnce(T) -> M>(
    observed: Result<Option<T>, E>,
    project: F,
    result: Result<Option<M>, E>,
) -> bool {
    match observed {
        Err(error) => result == Err(error),
        Ok(None) => result == Ok(None),
        Ok(Some(record)) => result is Ok && result->Ok_0 is Some
            && project.ensures((record,), result->Ok_0->Some_0),
    }
}

pub open spec fn observe_artifact_audit_result(
    audit: ArtifactAuditView<'_>, binding: ArtifactBindingView<'_>, created_at: &str,
    result: ArtifactAuditBinding,
) -> bool {
    &&& result.agent_matches == (audit.target_agent is Some
        && audit.target_agent->Some_0@ == binding.agent.0@)
    &&& result.owner_matches == ((audit.owner.0, audit.owner.1@)
        == (binding.owner.0, binding.owner.1@))
    &&& (result.sandbox_matches && result.sandbox_created_at_matches)
        == ((audit.sandbox.0@, audit.sandbox.1@) == (binding.sandbox.0@, binding.sandbox.1@))
    &&& result.sandbox_matches == (audit.sandbox.0@ == binding.sandbox.0@)
    &&& result.sandbox_created_at_matches == (audit.sandbox.1@ == binding.sandbox.1@)
    &&& result.manages_sharing == (audit.capability == 9)
    &&& result.captured_at_matches == (audit.captured_at@ == created_at@)
}

pub open spec fn artifact_audit_agrees(audit: ArtifactAuditBinding) -> bool {
    (audit.agent_matches, audit.owner_matches, audit.sandbox_matches,
        audit.sandbox_created_at_matches, audit.manages_sharing, audit.captured_at_matches)
        == (true, true, true, true, true, true)
}

pub open spec fn artifact_audit_binding_result(audit: ArtifactAuditBinding, result: bool) -> bool {
    result == artifact_audit_agrees(audit)
}

pub open spec fn retained_artifact_identity(identity: ArtifactIdentity<'_>) -> bool {
    artifact_id_result(identity.id, true) && identity.agent_id@ == identity.bound_agent_id@
}

pub open spec fn artifact_metadata_integrity_result(
    identity: ArtifactIdentity<'_>,
    name_valid: bool,
    media_valid: bool,
    timestamp_valid: bool,
    audit: ArtifactAuditBinding,
    result: Result<(), DocumentError>,
) -> bool {
    let digest = vstd::utf8::encode_utf8(identity.sha256@);
    let valid = retained_artifact_identity(identity) && artifact_audit_agrees(audit)
        && name_valid && media_valid && timestamp_valid
        && 1 <= identity.size_bytes <= 1048576 && digest_bytes_result(digest, true);
    result == if valid { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn artifact_content_integrity_result(
    identity: ArtifactIdentity<'_>,
    decoded_size: u64,
    computed_sha256: &str,
    timestamp_valid: bool,
    audit: ArtifactAuditBinding,
    result: Result<(), DocumentError>,
) -> bool {
    let valid = retained_artifact_identity(identity) && artifact_audit_agrees(audit)
        && timestamp_valid && identity.size_bytes == decoded_size && identity.sha256@ == computed_sha256@;
    result == if valid { Ok(()) } else { Err(DocumentError::Corrupt) }
}

#[verifier::prophetic]
pub open spec fn artifact_metadata_projection_ready<T, M, E, F: FnOnce(T) -> M>(
    observed: Result<Option<T>, E>, project: F,
) -> bool {
    match observed {
        Ok(Some(record)) => project.requires((record,))
            && crate::agent_artifact_authority::unique_artifact_observation_at(project, record),
        _ => true,
    }
}
}
