use cma_types::AgentId;

use super::AgentAuthorizationRevision;
use crate::sandbox::AgentOperationKind;

#[test]
fn credential_and_grant_revision_rotation_preserve_the_same_idempotency_scope() {
    let mut authority = AgentAuthorizationRevision {
        replay_principal: None,
        authority_id: "bridge-grant-one".into(),
        policy_revision: 1,
        grant_revision: Some(3),
    };
    let agent = AgentId("agt_existing".into());
    let scope = authority.idempotency_scope(&agent, AgentOperationKind::SendMessage);
    authority.policy_revision += 1;
    authority.grant_revision = Some(4);
    assert_eq!(
        scope,
        authority.idempotency_scope(&agent, AgentOperationKind::SendMessage)
    );
    assert_ne!(
        scope,
        authority.idempotency_scope(&agent, AgentOperationKind::Steer)
    );
    assert_ne!(
        scope,
        authority.idempotency_scope(
            &AgentId("agt_another".into()),
            AgentOperationKind::SendMessage
        )
    );
    authority.authority_id = "bridge-grant-two".into();
    assert_ne!(
        scope,
        authority.idempotency_scope(&agent, AgentOperationKind::SendMessage)
    );
}

#[test]
fn payload_checks_follow_valid_text_and_stop_on_the_first_failure() {
    use super::external_event::{validate_event_fields, EventText};
    use std::cell::Cell;

    let valid = EventText {
        source: "source",
        provider: Some("provider"),
        conversation: "conversation",
        event: "event",
        reference: "reference",
    };
    for invalid in [
        EventText {
            source: "",
            ..valid
        },
        EventText {
            provider: Some(""),
            ..valid
        },
        EventText {
            conversation: "",
            ..valid
        },
        EventText { event: "", ..valid },
        EventText {
            reference: "",
            ..valid
        },
    ] {
        assert_eq!(
            validate_event_fields(invalid, || panic!("object"), || panic!("encode")),
            Err(())
        );
    }

    for (object, size, expected) in [
        (false, Some(1), Err(())),
        (true, None, Err(())),
        (true, Some(1_048_577), Err(())),
        (true, Some(1_048_576), Ok(())),
    ] {
        let calls = Cell::new(0);
        let result = validate_event_fields(
            EventText { ..valid },
            || {
                assert_eq!(calls.replace(1), 0);
                object
            },
            || {
                assert_eq!(calls.replace(2), 1);
                size
            },
        );
        assert_eq!(result, expected);
        assert_eq!(calls.get(), if object { 2 } else { 1 });
    }
}
