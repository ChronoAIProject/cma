use cma_sandbox_domain::agent_operation::{
    AgentApprovalDecision, AgentOperationIntent, AgentOperationRecord,
};
use cma_sandbox_domain::SandboxModelError;

#[test]
fn operation_intent_preserves_approval_and_digest_boundaries() {
    let at = "2026-01-02T03:04:05Z";
    let invalid = Err(SandboxModelError::invalid_value("agent.operation.intent"));
    assert_eq!(
        AgentOperationIntent::answer_approval("  request β  ".into(), AgentApprovalDecision::Abort),
        Ok(AgentOperationIntent::AnswerApproval {
            approval_id: "  request β  ".into(),
            decision: AgentApprovalDecision::Abort,
        }),
    );
    let maximum = "é".repeat(256);
    assert_eq!(
        AgentOperationIntent::answer_approval(maximum.clone(), AgentApprovalDecision::Allow),
        Ok(AgentOperationIntent::AnswerApproval {
            approval_id: maximum.clone(),
            decision: AgentApprovalDecision::Allow,
        }),
    );
    for id in ["".into(), " ".into(), "validid".into(), maximum + "a"] {
        assert_eq!(
            AgentOperationIntent::answer_approval(id, AgentApprovalDecision::Deny),
            invalid
        );
    }
    let valid_intent = AgentOperationIntent::SendMessage {
        payload_sha256: "a9".repeat(32),
    };
    assert_eq!(
        AgentOperationRecord::new(1, 1, 1, valid_intent.clone(), at.into())
            .unwrap()
            .intent,
        valid_intent,
    );
    for digest in [
        "a".repeat(63),
        "A".repeat(64),
        "a".repeat(65),
        "g".repeat(64),
    ] {
        let intent = AgentOperationIntent::Steer {
            payload_sha256: digest,
        };
        assert_eq!(
            AgentOperationRecord::new(1, 1, 1, intent, at.into()),
            Err(SandboxModelError::invalid_value("agent.operation.intent")),
        );
    }
}

#[test]
fn retained_intent_validates_current_previous_and_refusal_priority() {
    use cma_sandbox_domain::agent_setting_record::AgentSettings;
    use cma_sandbox_domain::profiles::{PermissionLevel, ThinkingEffort};

    let at = "2026-01-02T03:04:05Z";
    let current = AgentSettings {
        model: "current".into(),
        reasoning_effort: ThinkingEffort::Low,
        permission_mode: PermissionLevel::Guarded,
        system_prompt: None,
    };
    let previous = AgentSettings {
        model: "previous".into(),
        system_prompt: Some("retained prompt".into()),
        ..current.clone()
    };
    let intent = AgentOperationIntent::UpdateSettings {
        settings: current.clone(),
        previous: Some(previous.clone()),
    };
    assert_eq!(
        AgentOperationRecord::new(7, 8, 9, intent.clone(), at.into())
            .unwrap()
            .intent,
        intent,
    );

    let refusal = Err(SandboxModelError::invalid_value("agent.operation.intent"));
    for (settings, previous) in [
        (
            AgentSettings {
                model: String::new(),
                ..current.clone()
            },
            None,
        ),
        (
            current,
            Some(AgentSettings {
                system_prompt: Some("\0".into()),
                ..previous
            }),
        ),
    ] {
        let intent = AgentOperationIntent::UpdateSettings { settings, previous };
        assert_eq!(
            AgentOperationRecord::new(0, 8, 9, intent, "invalid".into()),
            refusal,
        );
    }
    assert_eq!(
        AgentOperationRecord::new(0, 8, 9, AgentOperationIntent::Interrupt, at.into()),
        Err(SandboxModelError::invalid_value("agent.operation")),
    );
}
