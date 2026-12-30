use cma_runtime_wire::{
    agent_capacity_recovery::{
        CapacityRecoveryConfirmation, CapacityRecoveryError, CapacityRecoveryRequest,
        ConfirmedAgentState, RetainedOutputBoundary,
    },
    wire::v4::StaleTurnStopRequest,
};

#[test]
fn retained_agent_recovery_keeps_request_and_refusal_bytes() {
    let bytes = br#"{"operation_key":"op","target":{"sandbox_id":"s","agent_id":"a","runtime":"opaque:address","boot_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","provision_generation":1,"home_identity":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","conversation_id":"conversation","conversation_generation":2,"original_open_operation":"agent:a:open:v1","original_open_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","active_turn":null},"writer_fence":1,"challenge":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#;
    let request: CapacityRecoveryRequest = serde_json::from_slice(bytes).unwrap();
    assert_eq!(request.target.runtime.as_str(), "opaque:address");
    assert_eq!(request.validate(), Ok(()));
    assert_eq!(serde_json::to_vec(&request).unwrap(), bytes);
    let mut invalid = request.clone();
    invalid.writer_fence = u64::MAX;
    assert_eq!(
        invalid.validate(),
        Err(CapacityRecoveryError::IdentityConflict)
    );
    for text in [
        String::from_utf8_lossy(bytes).replace(r#""writer_fence":1,"#, ""),
        String::from_utf8_lossy(bytes)
            .replace(r#""writer_fence":1"#, r#""writer_fence":1,"future":true"#),
    ] {
        assert!(serde_json::from_str::<CapacityRecoveryRequest>(&text).is_err());
    }

    let mut confirmation = CapacityRecoveryConfirmation {
        request: request.clone(),
        native_state: ConfirmedAgentState::Idle,
        output: RetainedOutputBoundary {
            stream_id: "stream".into(),
            acknowledged_through: 0,
            first_retained: 1,
            observed_through: 0,
        },
    };
    assert_eq!(confirmation.validate_for(&request), Ok(()));
    confirmation.output.observed_through = u64::MAX;
    assert_eq!(
        confirmation.validate_for(&request),
        Err(CapacityRecoveryError::OutputUnconfirmed)
    );
    confirmation.native_state = ConfirmedAgentState::Working {
        prompt_id: "unrelated".into(),
    };
    assert_eq!(
        confirmation.validate_for(&request),
        Err(CapacityRecoveryError::StateUnconfirmed)
    );
    assert_eq!(
        confirmation.validate_for(&invalid),
        Err(CapacityRecoveryError::IdentityConflict)
    );
}

#[test]
fn stale_turn_stop_uses_the_opaque_runtime_address() {
    let bytes = br#"{"rt_op_id":"stop","target":{"sandbox_id":"s","slot":"a","runtime":"opaque:address","runtime_boot":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","runtime_generation":1,"conversation_id":"conversation","conversation_generation":2,"command_id":"cmd","operation_sequence":3,"turn_sequence":4,"writer_epoch":5,"stream_id":null}}"#;
    let request: StaleTurnStopRequest = serde_json::from_slice(bytes).unwrap();
    assert_eq!(request.target.runtime.as_str(), "opaque:address");
    assert!(request.target.is_valid());
    assert_eq!(serde_json::to_vec(&request).unwrap(), bytes);
    let mut invalid = request.target;
    invalid.stream_id = Some("not-a-uuid".into());
    assert!(!invalid.is_valid());
}
