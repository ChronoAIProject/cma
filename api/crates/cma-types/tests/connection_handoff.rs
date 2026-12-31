use cma_types::BrokerHandoffState;

#[test]
fn service_connection_handoff_states_keep_their_existing_wire_tags() {
    for (state, json) in [
        (BrokerHandoffState::Pending, r#""pending""#),
        (BrokerHandoffState::Satisfied, r#""satisfied""#),
        (BrokerHandoffState::Expired, r#""expired""#),
        (BrokerHandoffState::Cancelled, r#""cancelled""#),
        (BrokerHandoffState::Failed, r#""failed""#),
    ] {
        assert_eq!(serde_json::to_string(&state).unwrap(), json);
        assert_eq!(
            serde_json::from_str::<BrokerHandoffState>(json).unwrap(),
            state
        );
    }

    for invalid in [r#""Pending""#, r#""canceled""#, r#""unknown""#, "null", "0"] {
        assert!(serde_json::from_str::<BrokerHandoffState>(invalid).is_err());
    }
}
