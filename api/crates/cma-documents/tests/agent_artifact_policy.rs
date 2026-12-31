use cma_documents::{
    agent_artifact_policy::{
        validate_artifact_lookup, validate_artifact_page_row, validate_artifact_replay,
        ArtifactReplayFields,
    },
    document_artifacts::DocumentError,
};

#[test]
fn artifact_replay_binds_every_retained_request_field() {
    let request = ArtifactReplayFields {
        id: "art_example",
        name: "notes.txt",
        media_type: "text/plain",
        content_base64: "eA==",
    };
    assert_eq!(
        validate_artifact_replay(request, request, true, true),
        Ok(())
    );

    let conflict = Err(DocumentError::IdempotencyConflict);
    assert_eq!(
        validate_artifact_replay(request, request, false, true),
        conflict
    );
    assert_eq!(
        validate_artifact_replay(request, request, true, false),
        conflict
    );
    for retained in [
        ArtifactReplayFields {
            id: "art_another",
            ..request
        },
        ArtifactReplayFields {
            name: "another.txt",
            ..request
        },
        ArtifactReplayFields {
            media_type: "text/markdown",
            ..request
        },
        ArtifactReplayFields {
            content_base64: "eQ==",
            ..request
        },
    ] {
        assert_eq!(
            validate_artifact_replay(retained, request, true, true),
            conflict
        );
    }
}

#[test]
fn artifact_point_lookup_and_lookahead_stay_in_scope() {
    let corrupt = Err(DocumentError::Corrupt);
    assert_eq!(validate_artifact_lookup("art_b", "art_b", true), Ok(()));
    assert_eq!(validate_artifact_lookup("art_b", "art_a", true), corrupt);
    assert_eq!(validate_artifact_lookup("art_b", "art_b", false), corrupt);

    assert_eq!(validate_artifact_page_row("art_b", None, true), Ok(()));
    assert_eq!(
        validate_artifact_page_row("art_b", Some("art_a"), true),
        Ok(())
    );
    assert_eq!(
        validate_artifact_page_row("art_b", Some("art_b"), true),
        corrupt
    );
    assert_eq!(
        validate_artifact_page_row("art_a", Some("art_b"), true),
        corrupt
    );
    assert_eq!(
        validate_artifact_page_row("art_b", Some("art_a"), false),
        corrupt
    );
}
