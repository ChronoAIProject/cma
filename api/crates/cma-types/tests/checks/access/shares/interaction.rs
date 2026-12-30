use super::*;

#[test]
fn interaction_requires_matching_evidence() {
    use AccessError::*;
    let current = scope();
    let whole = ResourceShare {
        selector: sandbox(),
        ..share()
    };
    let isolated = ResourceScope {
        sharing_isolation: SharingIsolation::IndependentlyIsolated,
        ..scope()
    };
    let check = |s: &ResourceShare, c: &ResourceScope| s.require_safe_interaction(c, &[]);
    assert_eq!(check(&share(), &current), Err(UnsafeInteractiveShare));
    assert_eq!(check(&share(), &isolated), Ok(()));
    assert_eq!(check(&by_link(), &current), Ok(()));
    assert_eq!(check(&whole, &current), Ok(()));
    assert_eq!(
        check(
            &ResourceShare {
                mode: ShareMode::View,
                ..share()
            },
            &current
        ),
        Ok(())
    );
    assert_eq!(
        check(
            &ResourceShare {
                revision: 0,
                ..by_link()
            },
            &isolated
        ),
        Err(NotFound)
    );
    assert_eq!(
        check(
            &share(),
            &ResourceScope {
                agent_id: None,
                ..isolated.clone()
            }
        ),
        Err(NotFound)
    );
    let wrong_owner = ResourceOwner::Person {
        subject: id("other"),
    };
    assert_eq!(
        check(
            &share(),
            &ResourceScope {
                owner: wrong_owner.clone(),
                ..isolated
            }
        ),
        Err(NotFound)
    );
    assert_eq!(
        check(
            &ResourceShare {
                id: "".into(),
                ..share()
            },
            &ResourceScope {
                agent_id: None,
                owner: wrong_owner.clone(),
                ..scope()
            }
        ),
        Err(NotFound)
    );
    for incompatible in [
        ResourceShare {
            revision: 0,
            ..whole.clone()
        },
        ResourceShare {
            owner: wrong_owner,
            issuer_actor: ResourceActor::Human {
                subject: id("other"),
            },
            ..whole.clone()
        },
        ResourceShare {
            target_org_id: id("other"),
            ..whole.clone()
        },
        ResourceShare {
            mode: ShareMode::View,
            ..whole.clone()
        },
        ResourceShare {
            revoked_at: Some(whole.created_at.clone()),
            ..whole.clone()
        },
        ResourceShare {
            selector: ResourceSelector::Sandbox {
                sandbox_id: SandboxId("z".into()),
            },
            ..whole.clone()
        },
        share(),
    ] {
        assert_eq!(
            share().require_safe_interaction(&current, std::slice::from_ref(&incompatible)),
            Err(UnsafeInteractiveShare)
        );
        assert_eq!(
            share().require_safe_interaction(&current, &[incompatible, whole.clone()]),
            Ok(())
        );
    }
}

#[test]
fn validity_precedes_exemptions_and_evidence_can_come_last() {
    use AccessError::*;
    let invalid_view = ResourceShare {
        revision: 0,
        mode: ShareMode::View,
        ..share()
    };
    assert_eq!(
        invalid_view.require_safe_interaction(&scope(), &[]),
        Err(NotFound)
    );
    let wrong_owner = ResourceScope {
        owner: ResourceOwner::Person {
            subject: id("other"),
        },
        ..scope()
    };
    let linked = ResourceShare {
        link: Some(AgentShareLink {
            audience: org(),
            accepted_subjects: vec![id("p"), id("q")],
            ..link()
        }),
        ..by_link()
    };
    assert!(linked.validate());
    assert_eq!(
        linked.require_safe_interaction(&wrong_owner, &[]),
        Err(NotFound)
    );
    let whole = ResourceShare {
        selector: sandbox(),
        ..share()
    };
    assert_eq!(
        share().require_safe_interaction(&scope(), &[share(), invalid_view, whole]),
        Ok(())
    );
    let revoked = ResourceShare {
        revoked_at: Some(share().created_at),
        ..share()
    };
    assert!(revoked.validate());
    assert_eq!(
        revoked.require_safe_interaction(&scope(), &[]),
        Err(UnsafeInteractiveShare)
    );
}
