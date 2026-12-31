use super::acp_provider_failure::classify_credit as classify;
use cma_sandbox_adapter::acp_credit_failure::RECOVERY;
use crate::hosted::acp::Outcome;
use crate::hosted::acp_turn::{scoped_turn_outcome, turn_outcome};
use crate::{ConversationUpdate, PromptIdentity};
use serde_json::json;

const REFUSAL: &str = "unexpected status 402 Payment Required: {\"error\":\"insufficient_credits\",\"error_code\":11300,\"message\":\"private upstream detail\"}";

#[test]
fn credit_failure_keeps_unicode_trim_and_opaque_transport_suffix() {
    let accepted = format!(
        "\u{2003}{}\nurl: private-route",
        REFUSAL.replace(": {", ":\u{2003}{")
    );
    let wrong_case = REFUSAL.replace("Payment Required", "payment Required");
    for bounded in [false, true] {
        assert!(classify(&accepted, bounded).is_some());
        assert!(classify(&wrong_case, bounded).is_none());
    }
}

#[test]
fn credit_failure_keeps_the_selected_decoder_size_policy() {
    let mut diagnostic = REFUSAL.to_owned();
    diagnostic.push_str(&"x".repeat(4 * 1024 * 1024));
    assert!(classify(&diagnostic, true).is_none());
    assert!(matches!(classify(&diagnostic, false),
        Some(Outcome::Failed { capability, message })
            if capability.as_deref() == Some("insufficient_credits") && message == RECOVERY));
    assert!(classify(REFUSAL, true).is_some());
}

#[test]
fn insufficient_credit_errors_are_safe_typed_and_keep_prompt_identity() {
    let prompt = PromptIdentity::new("original-conversation", 1, 3);
    for diagnostic in [REFUSAL.to_owned(), format!("{REFUSAL}\nurl: private-route")] {
        let outcome = turn_outcome(json!({"error": {"message": diagnostic}}));
        assert!(
            matches!(scoped_turn_outcome(outcome, true, Some(prompt.clone())),
            ConversationUpdate::FailedForPrompt { prompt_id, capability, message }
            if prompt_id == prompt && capability.as_deref() == Some("insufficient_credits")
                && message == RECOVERY && !message.contains("private"))
        );
    }
}

#[test]
fn terminal_metadata_is_classified_but_recovered_warning_stays_successful() {
    for (severity, failed) in [("error", true), ("warning", false)] {
        let outcome = turn_outcome(json!({"result": {
            "stopReason": "end_turn",
            "_meta": {"jetbrains": {"air": {"sessionFailure": {
                "severity": severity, "title": REFUSAL
            }}}}
        }}));
        if failed {
            assert!(matches!(outcome, Outcome::Failed { capability, message }
                if capability.as_deref() == Some("insufficient_credits") && message == RECOVERY));
        } else {
            assert!(matches!(outcome, Outcome::Ended(_)));
        }
    }
}

#[test]
fn unrelated_and_ambiguous_diagnostics_do_not_become_credit_failures() {
    for diagnostic in [
        "402 insufficient_credits",
        "unexpected status 402 Payment Required: not json",
        "unexpected status 402 Payment Required: {}",
        "unexpected status 402 Payment Required: {\"error\":\"insufficient_credits\"}",
        "unexpected status 402 Payment Required: {\"error\":\"insufficient_credits\",\"error_code\":11301}",
        "unexpected status 402 Payment Required: {\"error\":\"other_error\",\"error_code\":11300}",
        "unexpected status 403 Forbidden: {\"error\":\"insufficient_credits\",\"error_code\":11300}",
    ] {
        assert!(classify(diagnostic, false).is_none(), "{diagnostic}");
        assert!(matches!(turn_outcome(json!({"error": {
            "message": diagnostic, "data": {"capability": "original_failure"}
        }})), Outcome::Failed { message, capability }
            if message.starts_with("The provider reported an error") && capability.as_deref() == Some("provider_turn_failed")));
    }
    assert!(matches!(
        turn_outcome(json!({"result": {"stopReason": "end_turn"}})),
        Outcome::Ended(_)
    ));
}
