use layer2_core::sandbox::agent_io::AgentInputPolicy as _;
use layer2_core::sandbox::{agent_io::ExternalEventContext, AgentOperationError};
use serde_json::json;

#[test]
fn external_event_refusals_keep_the_agent_operation_error() {
    const EXPECTED: &str = "agent request is invalid: external event context is invalid";
    for (source_id, payload) in [("", json!({})), ("source", json!([]))] {
        let event = ExternalEventContext {
            provider_conversation_id: None,
            source_id: source_id.into(),
            conversation_id: "conversation".into(),
            event_id: "event".into(),
            reference: "reference".into(),
            payload,
        };
        let error = event.validate().unwrap_err();
        assert_eq!(error.to_string(), EXPECTED);
        let converted = AgentOperationError::from(error);
        assert!(matches!(converted, AgentOperationError::InvalidRequest(_)));
        assert_eq!(converted.to_string(), EXPECTED);
    }
}

#[test]
fn layer2_uses_the_original_event_type_in_input_and_validation() {
    use cma_conversation_types::{
        sandbox::agent_io::{AgentContent as ValueContent, ExternalEventContext as ValueContext},
        ConversationValueError,
    };
    use layer2_core::sandbox::agent_io::{AgentContent, AgentInput};

    const VALIDATE: fn(&ExternalEventContext) -> Result<(), ConversationValueError> =
        ValueContext::validate;

    let valid = ValueContext {
        provider_conversation_id: Some("provider".into()),
        source_id: "source".into(),
        conversation_id: "conversation".into(),
        event_id: "event".into(),
        reference: "ref-é".into(),
        payload: json!({"ordered": [2, 1]}),
    };
    assert_eq!(VALIDATE(&valid), Ok(()));
    let mut input = AgentInput::text("message");
    let content: ValueContent = AgentContent::ExternalEvent {
        context: valid.clone(),
    };
    input.content.push(content);
    assert_eq!(input.external_event(), Some(&valid));
    assert_eq!(input.canonical(), Ok(input.clone()));

    let corruptions: [fn(&mut ValueContext); 6] = [
        |event| event.provider_conversation_id = Some(String::new()),
        |event| event.source_id.clear(),
        |event| event.conversation_id.clear(),
        |event| event.event_id.clear(),
        |event| event.reference.clear(),
        |event| event.payload = json!([]),
    ];
    for corrupt in corruptions {
        let mut event = valid.clone();
        corrupt(&mut event);
        let mut input = AgentInput::text("message");
        input.content.push(AgentContent::ExternalEvent {
            context: event.clone(),
        });
        assert_eq!(
            VALIDATE(&event),
            Err(ConversationValueError::InvalidRequest(
                "external event context is invalid".into()
            ))
        );
        let error = input.canonical().unwrap_err();
        assert_eq!(
            error,
            AgentOperationError::InvalidRequest("external event context is invalid".into())
        );
        assert_eq!(
            error.to_string(),
            "agent request is invalid: external event context is invalid"
        );
        assert_eq!(error.code(), "invalid_agent_operation");
        assert!(std::error::Error::source(&error).is_none());
    }
}

#[test]
fn layer2_counts_the_rendered_suffix_in_utf8_bytes() {
    use layer2_core::sandbox::agent_io::{AgentContent, AgentInput};

    let event = ExternalEventContext {
        provider_conversation_id: None,
        source_id: "source".into(),
        conversation_id: "conversation".into(),
        event_id: "event".into(),
        reference: "ref-é".into(),
        payload: json!({}),
    };
    assert_eq!(event.runtime_reference(), "\n\nevent_ref: ref-é");
    for index in [0, 1] {
        // The literal suffix occupies 19 bytes, including the two-byte é.
        let mut input = AgentInput::text("a".repeat(262_144 - 19));
        input.content.insert(
            index,
            AgentContent::ExternalEvent {
                context: event.clone(),
            },
        );
        assert_eq!(input.canonical(), Ok(input.clone()));

        let AgentContent::Text { text } = &mut input.content[1 - index] else {
            unreachable!()
        };
        text.push('a');
        assert_eq!(
            input.canonical(),
            Err(AgentOperationError::InvalidRequest(
                "input is too large".into()
            ))
        );
    }
}
