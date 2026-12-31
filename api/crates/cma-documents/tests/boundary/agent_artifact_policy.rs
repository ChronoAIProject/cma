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

#[test]
fn artifact_replay_retains_the_exact_historical_actor() {
    use cma_documents::agent_artifact_policy::{artifact_actor_matches, ArtifactActorView::*};

    let original = Api("fixture", Some("original"));
    assert!(artifact_actor_matches(original, original));
    assert!(!artifact_actor_matches(original, Api("fixture", Some("different"))));
    assert!(!artifact_actor_matches(original, Api("fixture", None)));
    assert!(!artifact_actor_matches(Api("fixture", None), Human("fixture")));
}

#[test]
fn artifact_service_page_authorizes_lookahead_and_retains_the_original_cursor() {
    use cma_documents::agent_artifact_policy::{
        select_artifact_service_page, ArtifactBindingView, ArtifactPageReadFailure,
    };

    let binding = ArtifactBindingView {
        owner: (false, "owner"),
        sandbox: ("sandbox", "created"),
        workspace: ("workspace", "created"),
        worktree: ("worktree", "digest"),
        agent: ("agent", "created"),
    };
    let rows = [("art_a", binding), ("art_b", binding)];
    let selected = select_artifact_service_page(&rows, 1, None, binding, |_| Ok::<_, u8>(()));
    assert!(matches!(selected, Ok(page) if page.take == 1 && page.next == Some("art_a")));
    let refused = select_artifact_service_page(&rows, 1, None, binding, |index| {
        if index == 1 { Err(9u8) } else { Ok(()) }
    });
    assert!(matches!(refused, Err(ArtifactPageReadFailure::Validation(1, 9))));
}
