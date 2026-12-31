use cma_access::startup_authority::{manual_startup_authority, StartupEnvelope};
use cma_types::{
    resource_access::{ResourceActor, ResourceOwner},
    SubjectId,
};

#[test]
fn only_original_personal_startup_message_is_admitted() {
    let subject = SubjectId("person_a".into());
    let owner = ResourceOwner::Person {
        subject: subject.clone(),
    };
    let organization = ResourceOwner::Organization {
        subject: subject.clone(),
    };
    let human = ResourceActor::Human {
        subject: subject.clone(),
    };
    let api = ResourceActor::Api {
        subject: subject.clone(),
        delegation_id: None,
    };
    let delegated = ResourceActor::Api {
        subject,
        delegation_id: Some("delegation_a".into()),
    };
    let foreign = ResourceActor::Human {
        subject: SubjectId("person_b".into()),
    };
    let original = StartupEnvelope {
        owner: &owner,
        actor: &human,
        api_source: true,
        message: true,
        source_reference: "create_a",
        correlation: "create_a",
        continuation: false,
        grant_revision: None,
        replay_principal: None,
    };
    assert!(manual_startup_authority(&original, "create_a"));
    assert!(manual_startup_authority(
        &StartupEnvelope {
            actor: &api,
            ..original
        },
        "create_a"
    ));
    for changed in [
        StartupEnvelope {
            owner: &organization,
            ..original
        },
        StartupEnvelope {
            actor: &delegated,
            ..original
        },
        StartupEnvelope {
            actor: &foreign,
            ..original
        },
        StartupEnvelope {
            api_source: false,
            ..original
        },
        StartupEnvelope {
            message: false,
            ..original
        },
        StartupEnvelope {
            source_reference: "create_b",
            ..original
        },
        StartupEnvelope {
            correlation: "create_b",
            ..original
        },
        StartupEnvelope {
            continuation: true,
            ..original
        },
        StartupEnvelope {
            grant_revision: Some(1),
            ..original
        },
        StartupEnvelope {
            replay_principal: Some("replay_a"),
            ..original
        },
    ] {
        assert!(!manual_startup_authority(&changed, "create_a"));
    }
    assert!(!manual_startup_authority(&original, "create_b"));
}
