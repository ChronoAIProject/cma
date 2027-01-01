use cma_conversation_domain::recorder_state::AgentLiveMessageIdentity;

#[test]
fn live_identity_keeps_the_recorded_fields_and_optional_source() {
    let mut identity = AgentLiveMessageIdentity {
        generation: 7,
        turn: 5,
        source: Some("provider-message".into()),
        id: "live-message".into(),
    };
    let sourced = r#"{"generation":7,"turn":5,"source":"provider-message","id":"live-message"}"#;
    assert_eq!(serde_json::to_string(&identity).unwrap(), sourced);
    assert_eq!(
        serde_json::from_str::<AgentLiveMessageIdentity>(sourced).unwrap(),
        identity
    );

    identity.source = None;
    let unsourced = r#"{"generation":7,"turn":5,"source":null,"id":"live-message"}"#;
    assert_eq!(serde_json::to_string(&identity).unwrap(), unsourced);
    assert_eq!(
        serde_json::from_str::<AgentLiveMessageIdentity>(unsourced).unwrap(),
        identity
    );
    let unknown = r#"{"generation":7,"turn":5,"source":null,"id":"live-message","extra":true}"#;
    assert!(serde_json::from_str::<AgentLiveMessageIdentity>(unknown).is_err());
}
