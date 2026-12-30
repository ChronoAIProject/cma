//! Agreement between a retained Agent artifact and its indexed envelope.

use cma_documents::document_artifacts::DocumentError;

pub(super) struct ArtifactEnvelopeAgreement {
    pub artifact_id: bool,
    pub agent_id: bool,
    pub binding: bool,
    pub schema_version: bool,
}

pub(super) fn validate_artifact_envelope(
    observed: ArtifactEnvelopeAgreement,
) -> Result<(), DocumentError> {
    if observed.artifact_id && observed.agent_id && observed.binding && observed.schema_version {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}
