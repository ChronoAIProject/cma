use agent_client_protocol_schema::v1::ToolCallStatus;
use cma_sandbox_contract::codex::deliverable_output::{failure_summary, is_failed_deliverable};
use serde_json::json;

#[test]
fn only_the_exact_failed_deliverable_route_is_selected() {
    let route = json!({"server": "cma_access", "tool": "describe_deliverable"});
    assert!(is_failed_deliverable(
        Some(&ToolCallStatus::Failed),
        Some(&route)
    ));
    assert!(!is_failed_deliverable(
        Some(&ToolCallStatus::Completed),
        Some(&route)
    ));
    assert!(!is_failed_deliverable(
        Some(&ToolCallStatus::Failed),
        Some(&json!({
            "server": "cma_access",
            "tool": "describe_deliverable_more"
        }))
    ));
    assert!(!is_failed_deliverable(
        Some(&ToolCallStatus::Failed),
        Some(&json!({"server": "other", "tool": "describe_deliverable"}))
    ));
    assert_eq!(
        failure_summary(None, Some(&route), Some(&json!({"error": "opaque"}))),
        None
    );
}

#[test]
fn transport_refusal_hides_remote_text_even_with_recognized_business_guidance() {
    let route = json!({"server": "cma_access", "tool": "describe_deliverable"});
    let output = json!({
        "error": "remote diagnostic must not reach the Agent log",
        "result": {"structuredContent": {"error": {"code": "runtime_busy", "retryable": true}}}
    });
    assert_eq!(
        failure_summary(Some(&ToolCallStatus::Failed), Some(&route), Some(&output)).as_deref(),
        Some("MCP call failed before a typed deliverable reply (mcp_transport_error). Retryable: unknown. Check the runtime and MCP connection before retrying the same resource."),
    );
}

#[test]
fn business_output_recognizes_both_allowed_retryability_values_but_hides_unknown_codes() {
    let route = json!({"server": "cma_access", "tool": "describe_deliverable"});
    for (code, retryable, expected) in [
        ("verification_unavailable", true, "This deliverable could not be verified (verification_unavailable). Retryable: true. Wait before retrying the same resource with current authority."),
        ("verification_unavailable", false, "This deliverable could not be verified (verification_unavailable). Retryable: false. Check service availability and configuration before trying again."),
        ("runtime_busy", false, "Deliverable result unavailable (result_projection_unavailable). Retryable: unknown. Check the operation history and runtime readiness before verifying the same resource again."),
        ("unrecognized remote text", true, "Deliverable result unavailable (result_projection_unavailable). Retryable: unknown. Check the operation history and runtime readiness before verifying the same resource again."),
    ] {
        let output = json!({
            "error": null,
            "result": {"structuredContent": {"error": {"code": code, "retryable": retryable, "message": "another remote diagnostic"}}}
        });
        assert_eq!(
            failure_summary(Some(&ToolCallStatus::Failed), Some(&route), Some(&output)).as_deref(),
            Some(expected),
        );
    }
}
