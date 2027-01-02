use super::*;
use crate::profiles::{PermissionLevel, ThinkingEffort};
use crate::sandbox::{AgentSettings, QueuedAgentMessage, QueuedMessageState};

const AT: &str = "2026-01-01T00:00:00Z";

fn settings() -> AgentSettings {
    AgentSettings {
        model: "model".into(),
        reasoning_effort: ThinkingEffort::Medium,
        permission_mode: PermissionLevel::Guarded,
        system_prompt: None,
    }
}

fn assert_invalid(result: Result<(), SandboxModelError>, field: &str) {
    assert_eq!(
        result.unwrap_err().to_string(),
        SandboxModelError::invalid_value(field).to_string()
    );
}

#[test]
fn retained_settings_preserve_field_refusal_order() {
    let mut settings = settings();
    settings.model = "é".repeat(128);
    settings.system_prompt = Some("é".repeat(16 * 1024));
    settings.validate().unwrap();
    settings.system_prompt = Some("first\0second".into());
    assert_invalid(settings.validate(), "agent.settings.system_prompt");
    settings.model.push('\u{2003}');
    assert_invalid(settings.validate(), "agent.settings.model");
}

#[test]
fn retained_operation_keeps_intent_header_and_shape_refusals() {
    let mut record = AgentOperationRecord::new(
        3,
        2,
        4,
        AgentOperationIntent::send_message("input"),
        AT.into(),
    )
    .unwrap();
    record.state = AgentOperationDelivery::ExecutionObserved;
    assert_invalid(record.validate(), "agent.operation.state");
    record.execution_observed_at = Some(AT.into());
    record.validate().unwrap();
    record.dispatch_fenced_at = "malformed".into();
    assert_invalid(record.validate(), "agent.operation");
    record.intent = AgentOperationIntent::SendMessage {
        payload_sha256: "A".repeat(64),
    };
    assert_invalid(record.validate(), "agent.operation.intent");

    let mut record =
        AgentOperationRecord::new(3, 2, 4, AgentOperationIntent::Interrupt, AT.into()).unwrap();
    let mut failure = AgentOperationFailure::new("code", "detail", AT).unwrap();
    failure.detail.clear();
    assert_invalid(failure.validate(), "agent.operation.failure");
    record.failure = Some(failure);
    assert_invalid(record.validate(), "agent.operation");

    let valid = AgentOperationIntent::RefreshContext {
        service_origin: Some("https://example.test:8443/".into()),
        revision: 1,
        readiness_receipt: "a0".repeat(32),
        guidance: "new guidance".into(),
        previous_guidance: vec!["old guidance".into()],
        settings: settings(),
        working_directory: Some("/workspace".into()),
    };
    valid.validate().unwrap();
    for wrong in [
        "invalid",
        "http://example.test",
        "https://user:password@example.test",
        "https://example.test/subpath",
        " https://example.test",
    ] {
        let mut intent = valid.clone();
        let AgentOperationIntent::RefreshContext { service_origin, .. } = &mut intent else {
            unreachable!()
        };
        *service_origin = Some(wrong.into());
        assert_invalid(intent.validate(), "agent.operation.intent");
    }

    let mut previous = settings();
    previous.system_prompt = Some("\0".into());
    assert_invalid(
        AgentOperationIntent::UpdateSettings {
            settings: settings(),
            previous: Some(previous),
        }
        .validate(),
        "agent.operation.intent",
    );
}

#[test]
fn retained_queue_validates_the_actual_digest_and_optional_fence() {
    let mut message = QueuedAgentMessage::new(1, "original input".into(), AT.into()).unwrap();
    message.validate().unwrap();
    message.state = QueuedMessageState::Delivered;
    assert_invalid(message.validate(), "agent.conversation.queued_messages");
    message.dispatch_fenced_at = Some("malformed".into());
    assert_invalid(message.validate(), "agent.conversation.queued_messages");
    message.dispatch_fenced_at = Some(AT.into());
    message.validate().unwrap();
    message.content.push('!');
    assert_invalid(message.validate(), "agent.conversation.queued_messages");
}
