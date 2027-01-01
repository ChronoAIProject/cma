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

mod observed {
    use cma_documents::agent_artifact_authority::{
        artifact_publication_fence_matches, artifact_publication_scope_matches,
        check_artifact_publication_deadline, ArtifactAuthorityError, ArtifactScopeView,
    };
    use std::cmp::Ordering;

    #[test]
    fn artifact_publication_requires_time_strictly_before_its_deadline() {
        assert_eq!(
            check_artifact_publication_deadline(Ordering::Less, || Err(7u8)),
            Err(ArtifactAuthorityError::Observation(7))
        );
        assert_eq!(
            check_artifact_publication_deadline::<u8, _>(Ordering::Less, || Ok(())),
            Ok(())
        );
        for order in [Ordering::Equal, Ordering::Greater] {
            assert_eq!(
                check_artifact_publication_deadline::<u8, _>(order, || {
                    panic!("capability must not be read after the window closes")
                }),
                Err(ArtifactAuthorityError::Rejected)
            );
        }
    }

    #[test]
    fn artifact_publication_compares_all_observed_fence_fields() {
        let fence = ("sandbox", "creation", 5);
        assert!(artifact_publication_fence_matches(fence, fence));
        for changed in [
            ("other", "creation", 5),
            ("sandbox", "recreated", 5),
            ("sandbox", "creation", 6),
        ] {
            assert!(!artifact_publication_fence_matches(changed, fence));
        }
    }

    #[test]
    fn artifact_publication_compares_all_observed_scope_fields() {
        let scope = ArtifactScopeView {
            sandbox: "sandbox",
            agent: Some("agent"),
            owner: (false, "owner"),
            independently_isolated: true,
        };
        assert!(artifact_publication_scope_matches(scope, scope));
        for changed in [
            ArtifactScopeView { sandbox: "other", ..scope },
            ArtifactScopeView { agent: None, ..scope },
            ArtifactScopeView { agent: Some("other"), ..scope },
            ArtifactScopeView { owner: (true, "owner"), ..scope },
            ArtifactScopeView { owner: (false, "other"), ..scope },
            ArtifactScopeView { independently_isolated: false, ..scope },
        ] {
            assert!(!artifact_publication_scope_matches(changed, scope));
        }
    }
}

#[test]
fn artifact_publication_requires_matching_direct_custody_after_valid_request() {
    use cma_documents::agent_artifact_authority::{
        artifact_caller_matches, check_artifact_publication_caller, ArtifactPublicationActor,
    };

    let caller = ("alice", &[1, 2][..]);
    let other = ("alice", &[1, 3][..]);
    let direct = || ArtifactPublicationActor::Api { subject: "alice", delegated: false };
    let delegated = || ArtifactPublicationActor::Api { subject: "alice", delegated: true };
    assert!(artifact_caller_matches(caller, caller));
    assert!(!artifact_caller_matches(caller, other));
    assert!(check_artifact_publication_caller(caller, caller, || true, direct));
    assert!(!check_artifact_publication_caller(caller, caller, || true, delegated));
    assert!(!check_artifact_publication_caller(
        caller,
        other,
        || panic!("principal read for a different caller"),
        || panic!("actor read for a different caller"),
    ));
    assert!(!check_artifact_publication_caller(
        caller,
        caller,
        || false,
        || panic!("actor read after principal refusal"),
    ));
}

#[test]
fn artifact_publication_keeps_the_raw_actor_and_delegation() {
    use cma_documents::agent_artifact_authority::{
        artifact_publication_actor, ArtifactPublicationActor,
    };
    use cma_types::{ids::LaunchId, resource_access::ResourceActor, SubjectId};

    let subject = SubjectId::new("subject");
    let human = ResourceActor::Human {
        subject: subject.clone(),
    };
    assert!(matches!(
        artifact_publication_actor(&human),
        ArtifactPublicationActor::Human("subject")
    ));
    for delegation_id in [None, Some(String::new()), Some("delegation".into())] {
        let delegated = delegation_id.is_some();
        let api = ResourceActor::Api {
            subject: subject.clone(),
            delegation_id,
        };
        assert!(matches!(
            artifact_publication_actor(&api),
            ArtifactPublicationActor::Api { subject: "subject", delegated: observed } if observed == delegated
        ));
    }
    let trigger = ResourceActor::Trigger {
        subject,
        launch_id: LaunchId("launch".into()),
    };
    assert!(matches!(
        artifact_publication_actor(&trigger),
        ArtifactPublicationActor::Other
    ));
}

#[test]
fn artifact_scope_keeps_the_raw_owner_and_isolation() {
    use cma_documents::agent_artifact_authority::observed_artifact_scope;
    use cma_types::{
        resource_access::{ResourceOwner, ResourceScope, SharingIsolation},
        AgentId, SandboxId, SubjectId,
    };

    let mut scope = ResourceScope {
        sandbox_id: SandboxId("sandbox".into()),
        agent_id: Some(AgentId("agent".into())),
        owner: ResourceOwner::Organization {
            subject: SubjectId::new("org"),
        },
        sharing_isolation: SharingIsolation::IndependentlyIsolated,
    };
    let isolated = observed_artifact_scope(&scope);
    assert_eq!(
        (
            isolated.sandbox,
            isolated.agent,
            isolated.owner,
            isolated.independently_isolated
        ),
        ("sandbox", Some("agent"), (true, "org"), true)
    );
    scope.owner = ResourceOwner::Person {
        subject: SubjectId::new("person"),
    };
    scope.sharing_isolation = SharingIsolation::Unproved;
    scope.agent_id = None;
    let unproved = observed_artifact_scope(&scope);
    assert_eq!(
        (
            unproved.agent,
            unproved.owner,
            unproved.independently_isolated
        ),
        (None, (false, "person"), false)
    );
}
