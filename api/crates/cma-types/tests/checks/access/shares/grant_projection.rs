use super::*;

#[test]
fn exact_share_facts_reach_interaction_safety() {
    use AccessError::{NotFound, UnsafeInteractiveShare};

    let owner = ResourceOwner::Person {
        subject: id(" Owñer "),
    };
    let issuer = ResourceActor::Human {
        subject: id(" Owñer "),
    };
    let candidate = ResourceShare {
        owner: owner.clone(),
        issuer_actor: issuer,
        selector: ResourceSelector::Agent {
            agent_id: AgentId(" Sandbox ".into()),
        },
        target_org_id: id(" Org "),
        ..share()
    };
    let current_scope = ResourceScope {
        sandbox_id: SandboxId(" Sandbox ".into()),
        agent_id: Some(AgentId(" Sandbox ".into())),
        owner,
        sharing_isolation: SharingIsolation::Unproved,
    };
    let whole = ResourceShare {
        selector: ResourceSelector::Sandbox {
            sandbox_id: SandboxId(" Sandbox ".into()),
        },
        ..candidate.clone()
    };

    assert!(candidate.validate());
    assert!(whole.validate());
    assert_eq!(
        candidate.require_safe_interaction(&current_scope, &[]),
        Err(UnsafeInteractiveShare)
    );
    assert_eq!(
        candidate.require_safe_interaction(&current_scope, std::slice::from_ref(&whole)),
        Ok(())
    );

    for incompatible in [
        ResourceShare {
            selector: ResourceSelector::Sandbox {
                sandbox_id: SandboxId("Sandbox".into()),
            },
            ..whole.clone()
        },
        ResourceShare {
            target_org_id: id("Org"),
            ..whole.clone()
        },
        ResourceShare {
            owner: ResourceOwner::Person {
                subject: id("Owñer"),
            },
            issuer_actor: ResourceActor::Human {
                subject: id("Owñer"),
            },
            ..whole.clone()
        },
        ResourceShare {
            revoked_at: Some(whole.created_at.clone()),
            ..whole.clone()
        },
        candidate.clone(),
    ] {
        assert!(incompatible.validate());
        assert_eq!(
            candidate.require_safe_interaction(&current_scope, std::slice::from_ref(&incompatible)),
            Err(UnsafeInteractiveShare)
        );
        assert_eq!(
            candidate.require_safe_interaction(&current_scope, &[incompatible, whole.clone()]),
            Ok(())
        );
    }

    let invalid_issuer = ResourceShare {
        issuer_actor: ResourceActor::Human {
            subject: id("Owñer"),
        },
        ..whole.clone()
    };
    assert_eq!(
        invalid_issuer.require_safe_interaction(&current_scope, &[]),
        Err(NotFound)
    );
    assert_eq!(
        candidate.require_safe_interaction(&current_scope, std::slice::from_ref(&invalid_issuer)),
        Err(UnsafeInteractiveShare)
    );
    assert_eq!(
        candidate.require_safe_interaction(&current_scope, &[invalid_issuer, whole.clone()]),
        Ok(())
    );

    let revoked = ResourceShare {
        revoked_at: Some(candidate.created_at.clone()),
        ..candidate.clone()
    };
    assert!(revoked.validate());
    assert_eq!(
        revoked.require_safe_interaction(&current_scope, std::slice::from_ref(&whole)),
        Ok(())
    );

    let linked = ResourceShare {
        target_org_id: id(""),
        link: Some(link()),
        mode: ShareMode::ViewWrite,
        ..candidate
    };
    assert!(linked.validate());
    assert_eq!(linked.require_safe_interaction(&current_scope, &[]), Ok(()));

    for (count, expected) in [(100, Ok(())), (101, Err(NotFound))] {
        let named = ResourceShare {
            link: Some(AgentShareLink {
                audience: AgentShareAudience::Users {
                    subjects: users(count),
                },
                accepted_subjects: vec![id("99")],
                ..link()
            }),
            ..linked.clone()
        };
        assert_eq!(
            named.require_safe_interaction(&current_scope, &[]),
            expected,
            "{count} named recipients"
        );
    }
    for (count, expected) in [(1000, Ok(())), (1001, Err(NotFound))] {
        let accepted = ResourceShare {
            link: Some(AgentShareLink {
                accepted_subjects: users(count),
                ..link()
            }),
            ..linked.clone()
        };
        assert_eq!(
            accepted.require_safe_interaction(&current_scope, &[]),
            expected,
            "{count} accepted subjects"
        );
    }

    let spaced_target = ResourceShare {
        target_org_id: id(" "),
        ..linked
    };
    assert_eq!(
        spaced_target.require_safe_interaction(&current_scope, &[]),
        Err(NotFound)
    );
}

#[test]
fn interaction_distinguishes_person_and_organization_owner() {
    use AccessError::NotFound;

    let view = ResourceShare {
        mode: ShareMode::View,
        ..share()
    };
    assert_eq!(view.require_safe_interaction(&scope(), &[]), Ok(()));
    let organization_scope = ResourceScope {
        owner: ResourceOwner::Organization { subject: id("p") },
        sharing_isolation: SharingIsolation::IndependentlyIsolated,
        ..scope()
    };
    assert_eq!(
        view.require_safe_interaction(&organization_scope, &[]),
        Err(NotFound)
    );
    let org_share = ResourceShare {
        owner: organization_scope.owner.clone(),
        ..view.clone()
    };
    assert!(!org_share.validate());
    assert_eq!(
        org_share.require_safe_interaction(&organization_scope, &[]),
        Err(NotFound)
    );

    for text in ["", " \t"] {
        let blank = ResourceShare {
            owner: ResourceOwner::Person { subject: id(text) },
            issuer_actor: ResourceActor::Human { subject: id(text) },
            ..view.clone()
        };
        let matching_scope = ResourceScope {
            owner: blank.owner.clone(),
            sharing_isolation: SharingIsolation::IndependentlyIsolated,
            ..scope()
        };
        assert!(!blank.validate());
        assert_eq!(
            blank.require_safe_interaction(&matching_scope, &[]),
            Err(NotFound)
        );
    }
}
