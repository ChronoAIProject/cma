use cma_runtime_wire::{
    agent_capacity_recovery::{
        CapacityRecoveryConfirmation, CapacityRecoveryError, CapacityRecoveryRequest,
        ConfirmedAgentState, RetainedOutputBoundary,
    },
    runtime::RuntimeHandle,
};

const REQUEST: &str = r#"{"operation_key":"op","target":{"sandbox_id":"sandbox","agent_id":"agent","runtime":"opaque:address","boot_id":"0123456789abcdef0123456789abcdef","provision_generation":3,"home_identity":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","conversation_id":"conversation","conversation_generation":4,"original_open_operation":"agent:agent:open:v1","original_open_sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","active_turn":9},"writer_fence":5,"challenge":"0123456789abcdef0123456789abcdef"}"#;

#[test]
fn recovery_validates_the_original_open_and_all_request_fields() {
    let request: CapacityRecoveryRequest = serde_json::from_str(REQUEST).unwrap();
    assert_eq!(serde_json::to_string(&request).unwrap(), REQUEST);
    assert_eq!(request.validate(), Ok(()));

    let mut invalid = request.clone();
    for (replace, value) in [
        ("op", " op"),
        ("sandbox", ""),
        ("agent", "agent\u{7f}"),
        ("opaque:address", "opaque:address "),
        ("conversation", ""),
        ("agent:agent:open:v1", "agent:another:open:v1"),
        (
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "ABCDEF",
        ),
    ] {
        let text = REQUEST.replacen(&format!("\"{replace}\""), &format!("\"{value}\""), 1);
        let parsed: CapacityRecoveryRequest = serde_json::from_str(&text).unwrap();
        assert_eq!(
            parsed.validate(),
            Err(CapacityRecoveryError::IdentityConflict)
        );
    }
    for bad_fence in [0, u64::MAX] {
        invalid.writer_fence = bad_fence;
        assert_eq!(
            invalid.validate(),
            Err(CapacityRecoveryError::IdentityConflict)
        );
    }
    invalid = request.clone();
    invalid.target.provision_generation = 0;
    assert_eq!(
        invalid.validate(),
        Err(CapacityRecoveryError::IdentityConflict)
    );
    invalid = request.clone();
    invalid.target.conversation_generation = 0;
    assert_eq!(
        invalid.validate(),
        Err(CapacityRecoveryError::IdentityConflict)
    );
    invalid = request.clone();
    invalid.target.runtime = RuntimeHandle::new("x".repeat(513));
    assert_eq!(
        invalid.validate(),
        Err(CapacityRecoveryError::IdentityConflict)
    );
    invalid = request.clone();
    invalid.target.home_identity = "x".repeat(44);
    assert_eq!(
        invalid.validate(),
        Err(CapacityRecoveryError::IdentityConflict)
    );
    invalid = request.clone();
    invalid.challenge = "A".repeat(32);
    assert_eq!(
        invalid.validate(),
        Err(CapacityRecoveryError::IdentityConflict)
    );
    invalid = request;
    for turn in [0, u64::MAX] {
        invalid.target.active_turn = Some(turn);
        assert_eq!(
            invalid.validate(),
            Err(CapacityRecoveryError::IdentityConflict)
        );
    }
}

#[test]
fn recovery_confirmation_keeps_identity_state_output_refusal_order() {
    let request: CapacityRecoveryRequest = serde_json::from_str(REQUEST).unwrap();
    let prompt_id =
        "cma-prompt-v1-4c5646e5067aa7e634fd701accae467f13d40c1a25ac52b30c2d011ff2006867"
            .to_string();
    let mut confirmation = CapacityRecoveryConfirmation {
        request: request.clone(),
        native_state: ConfirmedAgentState::WaitingApproval {
            prompt_id: prompt_id.clone(),
            approval_id: "approval".into(),
        },
        output: RetainedOutputBoundary {
            stream_id: "stream".into(),
            acknowledged_through: u64::MAX - 1,
            first_retained: u64::MAX,
            observed_through: u64::MAX - 1,
        },
    };
    assert_eq!(confirmation.validate_for(&request), Ok(()));
    confirmation.output.acknowledged_through = u64::MAX;
    assert_eq!(
        confirmation.validate_for(&request),
        Err(CapacityRecoveryError::OutputUnconfirmed)
    );
    confirmation.native_state = ConfirmedAgentState::WaitingApproval {
        prompt_id: prompt_id.clone(),
        approval_id: " approval".into(),
    };
    assert_eq!(
        confirmation.validate_for(&request),
        Err(CapacityRecoveryError::StateUnconfirmed)
    );
    confirmation.request.challenge = "0".repeat(32);
    assert_eq!(
        confirmation.validate_for(&request),
        Err(CapacityRecoveryError::IdentityConflict)
    );
    confirmation.request = request.clone();
    confirmation.native_state = ConfirmedAgentState::Working { prompt_id };
    confirmation.output.acknowledged_through = 7;
    confirmation.output.first_retained = 8;
    confirmation.output.observed_through = 6;
    assert_eq!(
        confirmation.validate_for(&request),
        Err(CapacityRecoveryError::OutputUnconfirmed)
    );
    confirmation.output.observed_through = 7;
    assert_eq!(confirmation.validate_for(&request), Ok(()));
    confirmation.native_state = ConfirmedAgentState::Idle;
    assert_eq!(
        confirmation.validate_for(&request),
        Err(CapacityRecoveryError::StateUnconfirmed)
    );
}
