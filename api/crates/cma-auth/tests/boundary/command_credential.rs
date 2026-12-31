use cma_auth::command_credential_rules::{
    command_actor_plan, command_actor_route, command_admission_route, command_receipt_route,
    human_command_attempt, human_request_custody_matches, input_receipt_credential_is_allowed,
    retained_human_subject, CommandActorRoute, CommandAdmissionRoute, CommandReceiptRoute,
    HumanCommandAttempt, HumanCommandDecision, RetainedSubjectRead,
};
use cma_auth::command_credential_rules::{
    owner_service_actor_matches, owner_service_authority_id, owner_service_credential_matches,
    owner_service_custody, OwnerServiceCustody,
};
use cma_types::resource_access::{CredentialContext, CredentialSource, ResourceActor};
use cma_types::{LaunchId, SubjectId};

#[test]
fn input_receipts_require_independent_custody() {
    assert!(input_receipt_credential_is_allowed(
        &CredentialSource::Independent {
            expires_at: Some(10u64)
        }
    ));
    for refused in [
        CredentialSource::Retained,
        CredentialSource::Binding,
        CredentialSource::RequestBoundRead { expires_at: 10u64 },
        CredentialSource::IdentityProxy {
            grant_digest: [1; 32],
        },
        CredentialSource::Delegated {
            grant_digest: [2; 32],
        },
    ] {
        assert!(!input_receipt_credential_is_allowed(&refused));
    }
}

#[test]
fn admission_preserves_each_credential_route() {
    for (source, route) in [
        (
            CredentialSource::Retained,
            CommandAdmissionRoute::VerifyPrincipal,
        ),
        (
            CredentialSource::Delegated {
                grant_digest: [1; 32],
            },
            CommandAdmissionRoute::VerifyPrincipal,
        ),
        (CredentialSource::Binding, CommandAdmissionRoute::Binding),
        (
            CredentialSource::Independent { expires_at: None },
            CommandAdmissionRoute::Independent,
        ),
        (
            CredentialSource::IdentityProxy {
                grant_digest: [2; 32],
            },
            CommandAdmissionRoute::IdentityProxy,
        ),
        (
            CredentialSource::RequestBoundRead { expires_at: 20u64 },
            CommandAdmissionRoute::RefuseReadCredential,
        ),
    ] {
        assert_eq!(command_admission_route(&source), route);
    }
}

#[test]
fn receipt_routes_keep_only_supported_custody() {
    for (source, route) in [
        (CredentialSource::Retained, CommandReceiptRoute::Retained),
        (
            CredentialSource::Delegated {
                grant_digest: [1; 32],
            },
            CommandReceiptRoute::Delegated,
        ),
        (CredentialSource::Binding, CommandReceiptRoute::Refuse),
        (
            CredentialSource::Independent { expires_at: None },
            CommandReceiptRoute::Independent,
        ),
        (
            CredentialSource::IdentityProxy {
                grant_digest: [2; 32],
            },
            CommandReceiptRoute::Refuse,
        ),
        (
            CredentialSource::RequestBoundRead { expires_at: 20u64 },
            CommandReceiptRoute::Refuse,
        ),
    ] {
        assert_eq!(command_receipt_route(&source), route);
    }
}

#[test]
fn actor_custody_applies_the_exact_namespace_and_grant() {
    let subject = SubjectId::new("actual-actor");
    let api = ResourceActor::Api {
        subject: subject.clone(),
        delegation_id: None,
    };
    let delegated = ResourceActor::Api {
        subject: subject.clone(),
        delegation_id: Some("original-grant".into()),
    };
    let human = ResourceActor::Human {
        subject: subject.clone(),
    };
    let trigger = ResourceActor::Trigger {
        subject: subject.clone(),
        launch_id: LaunchId("launch".into()),
    };
    assert_eq!(
        command_actor_route(&api, b"api:"),
        CommandActorRoute::Api(&subject)
    );
    assert_eq!(
        command_actor_route(&api, b"nyxid-proxy:retained"),
        CommandActorRoute::Proxy(&subject)
    );
    for authority in [b"api:".as_slice(), b"nyxid-proxy:retained"] {
        assert_eq!(
            command_actor_route(&delegated, authority),
            CommandActorRoute::Delegated(&subject, "original-grant")
        );
        assert_eq!(
            command_actor_route(&human, authority),
            CommandActorRoute::Refuse
        );
        assert_eq!(
            command_actor_route(&trigger, authority),
            CommandActorRoute::Refuse
        );
    }
    for authority in [b"api".as_slice(), b"API:retained", b"other:api:retained"] {
        assert_eq!(
            command_actor_route(&human, authority),
            CommandActorRoute::Personal(&subject)
        );
        assert_eq!(
            command_actor_route(&api, authority),
            CommandActorRoute::Personal(&subject)
        );
    }
}

#[test]
fn actor_custody_checks_only_the_requested_ordinary_subject() {
    let subject = SubjectId::new("actual-actor");
    let human = ResourceActor::Human {
        subject: subject.clone(),
    };
    let checked = command_actor_plan(&human, b"personal:retained", true);
    let unchecked = command_actor_plan(&human, b"personal:retained", false);
    assert_eq!(checked.standing_subject, Some(&subject));
    assert_eq!(unchecked.standing_subject, None);
    assert_eq!(checked.custody, CommandActorRoute::Personal(&subject));
    assert_eq!(unchecked.custody, CommandActorRoute::Personal(&subject));

    let unavailable_subject = ResourceActor::Human {
        subject: SubjectId::new(""),
    };
    assert_eq!(
        command_actor_plan(&unavailable_subject, b"personal:retained", true).standing_subject,
        None
    );
}

#[test]
fn deferred_human_attempt_keeps_deadline_and_first_rotation() {
    for (remaining_nanos, decision) in [
        (Some(1), HumanCommandDecision::Return("authority")),
        (Some(0), HumanCommandDecision::Unavailable),
        (None, HumanCommandDecision::Unavailable),
    ] {
        assert_eq!(
            human_command_attempt(
                0,
                HumanCommandAttempt::<_, u16>::Verified {
                    output: "authority",
                    remaining_nanos,
                }
            ),
            decision
        );
    }
    assert_eq!(
        human_command_attempt(0, HumanCommandAttempt::<&str, _>::Rotated(12)),
        HumanCommandDecision::Retry(12)
    );
    assert_eq!(
        human_command_attempt(1, HumanCommandAttempt::<&str, _>::Rotated(12)),
        HumanCommandDecision::Unavailable
    );
    assert_eq!(
        human_command_attempt(1, HumanCommandAttempt::<&str, u16>::Revoked),
        HumanCommandDecision::Revoked
    );
}

#[test]
fn retained_human_subject_distinguishes_absence_from_failure() {
    let subject = SubjectId::new("retained-actor");
    assert_eq!(
        retained_human_subject(Ok::<_, u8>(Some(subject.clone()))),
        RetainedSubjectRead::Present(subject)
    );
    assert_eq!(
        retained_human_subject(Ok::<Option<SubjectId>, u8>(None)),
        RetainedSubjectRead::Revoked
    );
    assert_eq!(
        retained_human_subject(Err::<Option<SubjectId>, _>(2)),
        RetainedSubjectRead::Unavailable
    );
}

#[test]
fn human_request_custody_uses_both_original_values() {
    assert!(human_request_custody_matches(
        "owner",
        "owner",
        Some("token"),
        "token"
    ));
    assert!(!human_request_custody_matches(
        "other",
        "owner",
        Some("token"),
        "token"
    ));
    assert!(!human_request_custody_matches(
        "owner",
        "owner",
        Some("other"),
        "token"
    ));
    assert!(!human_request_custody_matches(
        "owner", "owner", None, "token"
    ));
}

#[test]
fn owner_service_actor_must_be_the_same_ordinary_subject() {
    let caller = SubjectId::new("owner");
    for actor in [
        ResourceActor::Human {
            subject: caller.clone(),
        },
        ResourceActor::Api {
            subject: caller.clone(),
            delegation_id: None,
        },
    ] {
        assert!(owner_service_actor_matches(&actor, &caller));
    }
    for actor in [
        ResourceActor::Human {
            subject: SubjectId::new("other"),
        },
        ResourceActor::Api {
            subject: caller.clone(),
            delegation_id: Some("delegate".into()),
        },
        ResourceActor::Trigger {
            subject: caller.clone(),
            launch_id: LaunchId("launch".into()),
        },
    ] {
        assert!(!owner_service_actor_matches(&actor, &caller));
    }
}

#[test]
fn owner_service_custody_requires_retained_or_finite_independent() {
    assert_eq!(
        owner_service_custody(&CredentialSource::<u64>::Retained),
        OwnerServiceCustody::RetainedPersonal
    );
    assert_eq!(
        owner_service_custody(&CredentialSource::Independent {
            expires_at: Some(1u64)
        }),
        OwnerServiceCustody::Independent
    );
    for source in [
        CredentialSource::<u64>::Independent { expires_at: None },
        CredentialSource::RequestBoundRead { expires_at: 1 },
        CredentialSource::Binding,
        CredentialSource::Delegated {
            grant_digest: [4; 32],
        },
        CredentialSource::IdentityProxy {
            grant_digest: [5; 32],
        },
    ] {
        assert_eq!(owner_service_custody(&source), OwnerServiceCustody::Refuse);
    }
}

#[test]
fn owner_service_credential_compares_all_original_fields() {
    let original = CredentialContext {
        issuer: "https://identity.example.test".into(),
        subject: SubjectId::new("owner"),
        credential_id: "original".into(),
    };
    assert!(owner_service_credential_matches(Some(&original), &original));
    assert!(!owner_service_credential_matches(None, &original));
    for changed in [
        CredentialContext {
            issuer: "https://other.example.test".into(),
            ..original.clone()
        },
        CredentialContext {
            subject: SubjectId::new("other"),
            ..original.clone()
        },
        CredentialContext {
            credential_id: "replaced".into(),
            ..original.clone()
        },
    ] {
        assert!(!owner_service_credential_matches(Some(&changed), &original));
    }
}

#[test]
fn owner_service_namespace_preserves_the_original_authority() {
    assert_eq!(
        owner_service_authority_id("api:fixture"),
        "owner-api:fixture"
    );
    assert_eq!(owner_service_authority_id(""), "owner-");
}
