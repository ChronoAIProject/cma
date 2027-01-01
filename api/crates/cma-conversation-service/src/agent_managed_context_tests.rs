use super::{AgentOperationIntent, refresh_request};
use layer2_core::sandbox::AgentSettings;

#[test]
fn refresh_request_retains_the_raw_intent_fields() {
    use cma_conversation_types::sandbox::AgentApprovalDecision;

    let settings = AgentSettings {
        model: "model-23".into(),
        reasoning_effort: layer2_core::profiles::ThinkingEffort::High,
        permission_mode: layer2_core::profiles::PermissionLevel::Guarded,
        system_prompt: Some("prompt-31".into()),
    };
    let intent = AgentOperationIntent::RefreshContext {
        service_origin: Some("origin-17".into()),
        revision: 41,
        readiness_receipt: "receipt-29".into(),
        guidance: "guidance-13".into(),
        previous_guidance: vec!["first".into(), "second".into()],
        settings: settings.clone(),
        working_directory: Some("/work/project".into()),
    };
    let request = refresh_request(&intent).unwrap();
    assert_eq!(request.origin, Some("origin-17"));
    assert_eq!(request.revision, 41);
    assert_eq!(request.receipt, "receipt-29");
    assert_eq!(request.guidance, "guidance-13");
    assert_eq!(request.prior_guidance, ["first", "second"]);
    assert_eq!(request.settings, &settings);
    assert_eq!(request.working_directory, Some("/work/project"));

    for intent in [
        AgentOperationIntent::UpdateSettings {
            settings,
            previous: None,
        },
        AgentOperationIntent::send_message("send"),
        AgentOperationIntent::steer("steer"),
        AgentOperationIntent::Interrupt,
        AgentOperationIntent::AnswerApproval {
            approval_id: "approval-7".into(),
            decision: AgentApprovalDecision::Deny,
        },
    ] {
        assert!(refresh_request(&intent).is_none(), "{intent:?}");
    }
}
