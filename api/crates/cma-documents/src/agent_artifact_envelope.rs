//! Agreement between a retained Agent artifact and its indexed envelope.

use crate::document_artifacts::DocumentError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_artifact_envelope_spec.rs");

/// Equality observations from the persisted BSON fields and the decoded record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ArtifactEnvelopeAgreement {
    pub artifact_id: bool,
    pub agent_id: bool,
    pub binding: bool,
    pub schema_version: bool,
}

/// Rule — All indexed envelope fields must agree with the retained record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_envelope_result(observed, result)))]
pub fn validate_artifact_envelope(
    observed: ArtifactEnvelopeAgreement,
) -> Result<(), DocumentError> {
    if observed.artifact_id && observed.agent_id && observed.binding && observed.schema_version {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}
