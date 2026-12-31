use cma_documents::agent_artifact_authority::{
    check_artifact_publication_snapshot, check_artifact_publication_window,
    check_artifact_read_caller, permits_artifact_publication, ArtifactAuthorityError,
    ArtifactPublicationActor,
};

#[test]
fn artifact_read_authority_checks_the_complete_context() {
    let caller = ("owner", &[1, 3, 5][..]);
    assert_eq!(check_artifact_read_caller(caller, caller), Ok(()));
    for context in [
        ("other", caller.1),
        ("owner", &[1, 3][..]),
        ("owner", &[1, 3, 5, 7][..]),
        ("owner", &[1, 5, 3][..]),
        ("owner", &[1, 4, 5][..]),
    ] {
        assert_eq!(
            check_artifact_read_caller(caller, context),
            Err(ArtifactAuthorityError::Rejected)
        );
    }
}

#[test]
fn artifact_publication_requires_a_direct_principal() {
    let human = ArtifactPublicationActor::Human("owner");
    let direct_api = ArtifactPublicationActor::Api {
        subject: "owner",
        delegated: false,
    };
    let delegated = ArtifactPublicationActor::Api {
        subject: "owner",
        delegated: true,
    };

    assert!(permits_artifact_publication(true, true, human, "owner"));
    assert!(permits_artifact_publication(
        true, true, direct_api, "owner"
    ));
    assert!(!permits_artifact_publication(
        true, true, delegated, "owner"
    ));
    assert!(!permits_artifact_publication(
        true,
        true,
        ArtifactPublicationActor::Other,
        "owner"
    ));
    assert!(!permits_artifact_publication(true, true, human, "other"));
    assert!(!permits_artifact_publication(false, true, human, "owner"));
    assert!(!permits_artifact_publication(true, false, human, "owner"));
}

#[test]
fn artifact_publication_prefers_the_expired_window() {
    assert_eq!(
        check_artifact_publication_window::<u8, _>(true, || panic!("expired capability lookup")),
        Err(ArtifactAuthorityError::Rejected),
    );
    assert_eq!(
        check_artifact_publication_window(false, || Err(7u8)),
        Err(ArtifactAuthorityError::Observation(7)),
    );
    assert_eq!(
        check_artifact_publication_window::<u8, _>(false, || Ok(())),
        Ok(())
    );
}

#[test]
fn artifact_publication_checks_snapshot_in_order() {
    assert_eq!(
        check_artifact_publication_snapshot::<u8, _, _>(
            false,
            || panic!("binding read for a changed fence"),
            || panic!("scope read for a changed fence"),
        ),
        Err(ArtifactAuthorityError::Rejected),
    );
    assert_eq!(
        check_artifact_publication_snapshot::<u8, _, _>(
            true,
            || Ok(false),
            || panic!("scope read for a changed binding"),
        ),
        Err(ArtifactAuthorityError::Rejected),
    );
    assert_eq!(
        check_artifact_publication_snapshot(
            true,
            || Err(7u8),
            || panic!("scope read after binding failure"),
        ),
        Err(ArtifactAuthorityError::Observation(7)),
    );
    assert_eq!(
        check_artifact_publication_snapshot(true, || Ok(true), || Err(9u8)),
        Err(ArtifactAuthorityError::Observation(9)),
    );
    assert_eq!(
        check_artifact_publication_snapshot::<u8, _, _>(true, || Ok(true), || Ok(false)),
        Err(ArtifactAuthorityError::Rejected),
    );
    assert_eq!(
        check_artifact_publication_snapshot::<u8, _, _>(true, || Ok(true), || Ok(true)),
        Ok(()),
    );
}
