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
