use crate::deliverable_reference_rules::artifact_id_result;
use crate::rules::digest_bytes_result;

verus! {
pub(crate) open spec fn artifact_audit_agrees(audit: ArtifactAuditBinding) -> bool {
    let required = seq![audit.agent_matches, audit.owner_matches, audit.sandbox_matches,
        audit.sandbox_created_at_matches, audit.manages_sharing, audit.captured_at_matches];
    forall|index: int| 0 <= index < required.len() ==> #[trigger] required[index]
}

pub(crate) open spec fn artifact_audit_binding_result(audit: ArtifactAuditBinding, result: bool) -> bool {
    result == artifact_audit_agrees(audit)
}

pub(crate) open spec fn retained_artifact_identity(identity: ArtifactIdentity<'_>) -> bool {
    artifact_id_result(identity.id, true) && identity.agent_id@ == identity.bound_agent_id@
}

pub(crate) open spec fn artifact_metadata_integrity_result(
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

pub(crate) open spec fn artifact_content_integrity_result(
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
}
