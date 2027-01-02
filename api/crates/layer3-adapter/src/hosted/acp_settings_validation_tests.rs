use futures_util::FutureExt as _;
use serde_json::json;

use super::super::retained_json::JsonFrame;
use super::{
    confirm_effort, confirm_mode_ack, legacy_instruction_resume_failed, rules, validate_model,
    AdapterError, ReasoningEffort,
};

#[test]
fn acp_model_id_preserves_unicode_and_utf8_bounds() {
    let at_cap = "é".repeat(128);
    let above_cap = format!("{at_cap}a");
    for accepted in ["a", "a b", "模型", at_cap.as_str()] {
        assert!(validate_model(accepted).is_ok());
    }
    for refused in [
        "",
        "\u{2003}model",
        "model\u{a0}",
        "a\u{85}b",
        "a\u{1f}b",
        &above_cap,
    ] {
        assert!(matches!(
            validate_model(refused),
            Err(AdapterError::Unsupported(_))
        ));
    }
}

#[test]
fn acp_mode_ack_requires_a_result_object() {
    assert!(confirm_mode_ack(&JsonFrame::legacy(json!({}))).is_ok());
    assert!(confirm_mode_ack(&JsonFrame::legacy(json!({"modeId": "other"}))).is_ok());
    for result in [json!(null), json!([]), json!(true), json!("read-only")] {
        assert!(matches!(
            confirm_mode_ack(&JsonFrame::legacy(result)),
            Err(AdapterError::Unavailable(detail))
                if &*detail == "runtime did not acknowledge requested permission"
        ));
    }
}

#[test]
fn acp_effort_ack_must_use_one_well_formed_option() {
    for response in [
        json!({}),
        json!({"configOptions": {}}),
        json!({"configOptions": null}),
        json!({"configOptions": []}),
        json!({"configOptions": "high"}),
        json!({"configOptions": [null, {"id": "reasoning_effort", "currentValue": 1}]}),
        json!({"configOptions": [
            {"id": "reasoning_effort", "currentValue": "low"},
            {"id": "another_option", "currentValue": "high"}
        ]}),
    ] {
        assert!(matches!(
            confirm_effort(&JsonFrame::legacy(response), ReasoningEffort::High),
            Err(AdapterError::Rejected(detail))
                if detail == "runtime did not confirm requested reasoning effort"
        ));
    }
    let exact = JsonFrame::legacy(json!({"configOptions": [
        {"id": "another_option", "currentValue": "high"},
        null,
        {"id": "reasoning_effort", "currentValue": "high"}
    ]}));
    assert!(confirm_effort(&exact, ReasoningEffort::High).is_ok());
}

#[tokio::test]
async fn acp_instruction_payload_checks_before_asking_the_provider() {
    let fixture = crate::hosted::acp::ingress::fixture::fixture();
    let exact = "é".repeat(16_384);
    let above = format!("{exact}a");
    assert!(rules::instruction_payload_allowed(exact.as_bytes()));
    assert!(rules::instruction_payload_allowed(b""));
    for bad in ["valid until\0this", above.as_str()] {
        assert!(matches!(
            fixture.bridge.validate_instructions(bad).now_or_never(),
            Some(Err(AdapterError::Unsupported(_)))
        ));
    }
    assert!(fixture.writes.lock().unwrap().is_empty());
    assert!(matches!(
        rules::instruction_support(false),
        rules::InstructionSupport::Unsupported,
    ));
}

#[test]
fn acp_legacy_instruction_recovery_keeps_the_exact_method_and_error_shape() {
    use super::super::retained_json::JsonPools;

    let body = json!({
        "code": -32603,
        "message": "Internal error",
        "data": {"details": "Cannot read properties of undefined (reading 'replace')"}
    });
    let exact = AdapterError::Rejected(format!("cma/agent-instructions: {body}"));
    let other = AdapterError::Rejected(format!("cma/agent-instructions-extra: {body}"));
    let unavailable = AdapterError::Unavailable(format!("cma/agent-instructions: {body}"));
    assert!(legacy_instruction_resume_failed(&exact, None).unwrap());
    assert!(!legacy_instruction_resume_failed(&other, None).unwrap());
    assert!(!legacy_instruction_resume_failed(&unavailable, None).unwrap());
    let malformed = AdapterError::Rejected("cma/agent-instructions: {".into());
    let wrong_shape = AdapterError::Rejected("cma/agent-instructions: {}".into());
    let ample = JsonPools::new(1024 * 1024, 1024 * 1024);
    assert!(legacy_instruction_resume_failed(&exact, Some(&ample)).unwrap());
    assert!(!legacy_instruction_resume_failed(&malformed, Some(&ample)).unwrap());
    assert!(!legacy_instruction_resume_failed(&malformed, None).unwrap());
    assert!(!legacy_instruction_resume_failed(&wrong_shape, Some(&ample)).unwrap());

    let no_scratch = JsonPools::new(1024 * 1024, 0);
    let no_tree = JsonPools::new(0, 1024 * 1024);
    let capacity = AdapterError::Unavailable(
        "pending Agent instructions recovery inspection at capacity".into(),
    );
    assert_eq!(
        legacy_instruction_resume_failed(&malformed, Some(&no_scratch)),
        Err(capacity.clone()),
    );
    assert_eq!(
        legacy_instruction_resume_failed(&exact, Some(&no_tree)),
        Err(capacity),
    );
    assert!(!legacy_instruction_resume_failed(&malformed, Some(&no_tree)).unwrap());
    assert!(!legacy_instruction_resume_failed(&other, Some(&no_scratch)).unwrap());
    assert!(!legacy_instruction_resume_failed(&unavailable, Some(&no_scratch)).unwrap());
    assert_eq!(
        rules::instruction_error_prefix(rules::InstructionRefusal::Rejected(
            "cma/agent-instructions: "
        )),
        Some("cma/agent-instructions: "),
    );
    assert_eq!(
        rules::instruction_error_prefix(rules::InstructionRefusal::Rejected(
            "cma/agent-instructions:"
        )),
        None,
    );
}

#[test]
fn acp_instruction_ack_needs_positive_application_session_and_digest() {
    for (applied, session, digest, expected) in [
        (Some(true), Some("original"), Some("digest"), true),
        (Some(false), Some("original"), Some("digest"), false),
        (None, Some("original"), Some("digest"), false),
        (Some(true), Some("foreign"), Some("digest"), false),
        (Some(true), Some("original"), Some("different"), false),
        (Some(true), Some("original"), None, false),
    ] {
        assert_eq!(
            rules::instruction_acknowledged(
                rules::InstructionAck {
                    applied,
                    session,
                    digest
                },
                "original",
                "digest",
            ),
            expected,
        );
    }
}
