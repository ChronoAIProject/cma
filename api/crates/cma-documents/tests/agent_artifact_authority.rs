use cma_documents::agent_artifact_authority::{
    check_artifact_publication_snapshot, check_artifact_publication_window,
    permits_artifact_publication, ArtifactAuthorityError,
};
use cma_types::{resource_access::ResourceActor, SubjectId};

#[test]
fn artifact_publication_requires_a_direct_principal() {
    let owner = SubjectId::new("owner");
    let other = SubjectId::new("other");
    let human = ResourceActor::Human {
        subject: owner.clone(),
    };
    let direct_api = ResourceActor::Api {
        subject: owner.clone(),
        delegation_id: None,
    };
    let delegated = ResourceActor::Api {
        subject: owner.clone(),
        delegation_id: Some("grant".into()),
    };
    assert!(permits_artifact_publication(true, true, &human, &owner));
    assert!(permits_artifact_publication(
        true,
        true,
        &direct_api,
        &owner
    ));
    assert!(!permits_artifact_publication(
        true, true, &delegated, &owner
    ));
    assert!(!permits_artifact_publication(true, true, &human, &other));
    assert!(!permits_artifact_publication(false, true, &human, &owner));
    assert!(!permits_artifact_publication(true, false, &human, &owner));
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
