use cma_conversation_types::sandbox::agent_io::{
    AdmissionReceipt, AgentCommand, AgentCommandEnvelope, AgentInputOrder, AgentSourceKind,
    ExternalEventContinuation,
};
use serde_json::json;
use std::collections::BTreeMap;

const LEGACY_ENVELOPE: &str = r#"{"schema_version":1,"command_id":"command","agent_id":"agent","owner":{"kind":"person","subject":"owner"},"actor":{"kind":"human","subject":"owner"},"source":{"kind":"api","reference":"request"},"correlation_id":"correlation","request_fingerprint":"current-fingerprint","authorization":{"authority_id":"authority-a","policy_revision":1,"grant_revision":null},"command":{"type":"message","input":{"content":[{"type":"text","text":"hello"}]},"order":{"type":"append"},"metadata":{}}}"#;

fn envelope() -> AgentCommandEnvelope {
    serde_json::from_str(LEGACY_ENVELOPE).unwrap()
}

fn provenance() -> ExternalEventContinuation {
    serde_json::from_value(json!({
        "parent_command_id": "parent",
        "parent_response_id": "response",
        "parent_fingerprint": "parent-fingerprint",
        "binding_generation": 2,
        "source_generation": null,
        "source_expires_at": 100,
        "artifact_id": "artifact",
        "source_proof": {"retained": true}
    }))
    .unwrap()
}

#[test]
fn admission_selectors_pin_source_order_and_continuation() {
    let mut envelope = envelope();
    assert_eq!(serde_json::to_string(&envelope).unwrap(), LEGACY_ENVELOPE);
    let orders = [
        AgentInputOrder::Append,
        AgentInputOrder::AfterTurn {
            turn_sequence: None,
        },
        AgentInputOrder::AfterLatestTurn { turn_sequence: 7 },
        AgentInputOrder::InterruptAfterTurn { turn_sequence: 7 },
    ];
    let interactive = [true, false, false, true];
    let ordinary = [true, false, false, false];
    for source in [AgentSourceKind::UserInterface, AgentSourceKind::Api] {
        envelope.source.kind = source;
        for ((order, expected), append) in orders.into_iter().zip(interactive).zip(ordinary) {
            if let AgentCommand::Message { order: stored, .. } = &mut envelope.command {
                *stored = order;
            }
            assert_eq!(envelope.is_interactive_followup(), expected);
            assert_eq!(envelope.is_ordinary_append(), append);
        }
    }
    envelope.command = AgentCommand::message("text");
    for source in [
        AgentSourceKind::Trigger,
        AgentSourceKind::Onboarding,
        AgentSourceKind::Channel,
    ] {
        envelope.source.kind = source;
        assert!(!envelope.is_interactive_followup());
        assert!(!envelope.is_ordinary_append());
    }
    envelope.source.kind = AgentSourceKind::Api;
    envelope.continuation = Some(provenance());
    assert!(!envelope.is_interactive_followup());
    assert!(!envelope.is_ordinary_append());
    envelope.continuation = None;
    envelope.command = AgentCommand::Interrupt;
    assert!(!envelope.is_interactive_followup());
    assert!(!envelope.is_ordinary_append());
}

#[test]
fn response_metadata_uses_all_five_retained_provenance_fields() {
    let mut envelope = envelope();
    if let AgentCommand::Message { metadata, .. } = &mut envelope.command {
        metadata.insert("cma_artifact_id".into(), "supplied".into());
    }
    assert_eq!(
        envelope.response_metadata(),
        BTreeMap::from([("cma_artifact_id".into(), "supplied".into())])
    );
    envelope.continuation = Some(provenance());
    assert_eq!(
        envelope.response_metadata(),
        BTreeMap::from([
            ("cma_parent_command_id".into(), "parent".into()),
            ("cma_parent_response_id".into(), "response".into()),
            ("cma_parent_fingerprint".into(), "parent-fingerprint".into()),
            ("cma_artifact_id".into(), "artifact".into()),
            (
                "cma_command_fingerprint".into(),
                "current-fingerprint".into()
            ),
        ]),
    );

    let receipt = json!({
        "envelope": envelope,
        "response_id": "new-response",
        "admitted_at": "2026-01-01T00:00:00Z",
        "agent_order": 5,
        "event_cursor": 17,
    });
    let loaded = serde_json::from_value::<AdmissionReceipt>(receipt.clone()).unwrap();
    assert_eq!(serde_json::to_value(loaded).unwrap(), receipt);
    envelope.continuation = None;
    envelope.command = AgentCommand::Interrupt;
    assert!(envelope.response_metadata().is_empty());
}

#[test]
fn continuation_key_uses_the_original_parent_and_artifact() {
    let mut record = provenance();
    assert_eq!(
        record.key(),
        "external-supplement-v1:4a1e6fa2c4ace0b3e5aa6668719576ddf88e6747e593c8b9b1b721a32dbfe18c"
    );
    record.parent_fingerprint = "different".into();
    record.source_generation = Some(77);
    assert_eq!(
        record.key(),
        "external-supplement-v1:4a1e6fa2c4ace0b3e5aa6668719576ddf88e6747e593c8b9b1b721a32dbfe18c"
    );
    record.artifact_id = "other".into();
    assert_ne!(
        record.key(),
        "external-supplement-v1:4a1e6fa2c4ace0b3e5aa6668719576ddf88e6747e593c8b9b1b721a32dbfe18c"
    );
}

#[test]
fn event_key_uses_the_envelope_authority_and_first_event_coordinates() {
    let mut envelope = envelope();
    assert_eq!(envelope.external_event_key(), None);
    envelope.command = serde_json::from_value(json!({
        "type": "message",
        "input": {"content": [
            {"type": "text", "text": "prefix"},
            {"type": "external_event", "context": {
                "source_id": "s1", "provider_conversation_id": "ignored-transport",
                "conversation_id": "conversation-1", "event_id": "first-event",
                "reference": "r1", "payload": {"position": 1}
            }},
            {"type": "external_event", "context": {
                "source_id": "s2", "conversation_id": "conversation-2", "event_id": "second-event",
                "reference": "r2", "payload": {"position": 2}
            }}
        ]}
    }))
    .unwrap();
    assert_eq!(
        envelope.external_event_key().as_deref(),
        Some("821e28ee7217f85e73aa80719f120377869eeaf87efae1c341e2c666a7cd36ef")
    );
    envelope.source.reference = "other source".into();
    assert_eq!(
        envelope.external_event_key().as_deref(),
        Some("821e28ee7217f85e73aa80719f120377869eeaf87efae1c341e2c666a7cd36ef")
    );
    envelope.authorization.authority_id = "other-authority".into();
    assert_ne!(
        envelope.external_event_key().as_deref(),
        Some("821e28ee7217f85e73aa80719f120377869eeaf87efae1c341e2c666a7cd36ef")
    );
}
