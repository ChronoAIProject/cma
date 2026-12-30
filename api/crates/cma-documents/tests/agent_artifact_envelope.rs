use cma_documents::{
    agent_artifact_envelope::{validate_artifact_envelope, ArtifactEnvelopeAgreement},
    document_artifacts::DocumentError,
};

#[test]
fn artifact_envelope_requires_each_indexed_field() {
    let exact = ArtifactEnvelopeAgreement {
        artifact_id: true,
        agent_id: true,
        binding: true,
        schema_version: true,
    };
    assert_eq!(validate_artifact_envelope(exact), Ok(()));
    for observed in [
        ArtifactEnvelopeAgreement {
            artifact_id: false,
            ..exact
        },
        ArtifactEnvelopeAgreement {
            agent_id: false,
            ..exact
        },
        ArtifactEnvelopeAgreement {
            binding: false,
            ..exact
        },
        ArtifactEnvelopeAgreement {
            schema_version: false,
            ..exact
        },
    ] {
        assert_eq!(
            validate_artifact_envelope(observed),
            Err(DocumentError::Corrupt)
        );
    }
}
