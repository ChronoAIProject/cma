use cma_documents::{
    agent_artifact_records::{
        decode_stored_artifact, validate_artifact_metadata, ArtifactAuditBinding,
    },
    agent_artifact_requests::AgentArtifactMetadata,
    document_artifacts::DocumentError,
};
use cma_types::AgentId;

fn metadata() -> AgentArtifactMetadata {
    AgentArtifactMetadata {
        id: "art_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
        agent_id: AgentId("agent".into()),
        name: "notes.txt".into(),
        media_type: "text/plain".into(),
        size_bytes: 1,
        sha256: "2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881".into(),
        created_at: "2026-01-01T00:00:00Z".into(),
    }
}

fn matching_audit() -> ArtifactAuditBinding {
    ArtifactAuditBinding {
        agent_matches: true,
        owner_matches: true,
        sandbox_matches: true,
        sandbox_created_at_matches: true,
        manages_sharing: true,
        captured_at_matches: true,
    }
}

#[test]
fn retained_pages_require_every_audit_dimension() {
    let metadata = metadata();
    let agent = &metadata.agent_id;
    let audit = matching_audit();
    assert_eq!(validate_artifact_metadata(&metadata, agent, audit), Ok(()));
    for mismatch in [
        ArtifactAuditBinding {
            agent_matches: false,
            ..audit
        },
        ArtifactAuditBinding {
            owner_matches: false,
            ..audit
        },
        ArtifactAuditBinding {
            sandbox_matches: false,
            ..audit
        },
        ArtifactAuditBinding {
            sandbox_created_at_matches: false,
            ..audit
        },
        ArtifactAuditBinding {
            manages_sharing: false,
            ..audit
        },
        ArtifactAuditBinding {
            captured_at_matches: false,
            ..audit
        },
    ] {
        assert_eq!(
            validate_artifact_metadata(&metadata, agent, mismatch),
            Err(DocumentError::Corrupt)
        );
        assert_eq!(
            decode_stored_artifact(&metadata, agent, "eA==", mismatch),
            Err(DocumentError::Corrupt)
        );
    }
    assert_eq!(
        validate_artifact_metadata(&metadata, &AgentId("other".into()), audit),
        Err(DocumentError::Corrupt)
    );

    let oversized = AgentArtifactMetadata {
        size_bytes: 1_048_577,
        ..metadata.clone()
    };
    assert_eq!(
        validate_artifact_metadata(&oversized, agent, audit),
        Err(DocumentError::Corrupt)
    );
    let malformed = AgentArtifactMetadata {
        created_at: "today".into(),
        ..metadata.clone()
    };
    assert_eq!(
        validate_artifact_metadata(&malformed, agent, audit),
        Err(DocumentError::Corrupt)
    );
    let wrong_spelling = AgentArtifactMetadata {
        sha256: metadata.sha256.to_uppercase(),
        ..metadata.clone()
    };
    assert_eq!(
        validate_artifact_metadata(&wrong_spelling, agent, audit),
        Err(DocumentError::Corrupt)
    );
    let wrong_media = AgentArtifactMetadata {
        media_type: "text/html".into(),
        ..metadata.clone()
    };
    assert_eq!(
        validate_artifact_metadata(&wrong_media, agent, audit),
        Err(DocumentError::Corrupt)
    );
    let wrong_name = AgentArtifactMetadata {
        name: "dir/notes.txt".into(),
        ..metadata.clone()
    };
    assert_eq!(
        validate_artifact_metadata(&wrong_name, agent, audit),
        Err(DocumentError::Corrupt)
    );
}

#[test]
fn retained_download_requires_exact_bytes_but_listing_uses_metadata() {
    let metadata = metadata();
    let agent = &metadata.agent_id;
    let audit = matching_audit();

    assert_eq!(
        decode_stored_artifact(&metadata, agent, "eA==", audit).unwrap(),
        b"x"
    );
    for raw in ["eQ==", "eHg=", "eA", ""] {
        assert_eq!(
            decode_stored_artifact(&metadata, agent, raw, audit),
            Err(DocumentError::Corrupt)
        );
        assert_eq!(validate_artifact_metadata(&metadata, agent, audit), Ok(()));
    }
}

#[test]
fn artifact_metadata_preserves_absence_and_store_errors() {
    use cma_documents::agent_artifact_records::project_artifact_metadata;
    let present = project_artifact_metadata::<_, _, &str, _>(Ok(Some((7, 9))), |row| row.1);
    assert_eq!(present, Ok(Some(9)));
    let absent = project_artifact_metadata::<u8, u8, &str, _>(Ok(None), |_| unreachable!());
    assert_eq!(absent, Ok(None));
    let failed = project_artifact_metadata::<u8, u8, _, _>(Err("failed"), |_| unreachable!());
    assert_eq!(failed, Err("failed"));
}
