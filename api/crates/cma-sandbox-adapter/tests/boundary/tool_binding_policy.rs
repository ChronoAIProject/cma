use cma_sandbox_adapter::{provider_relay_policy::RelayOrigin, tool_binding_policy::*};

#[test]
fn tool_binding_checks_the_original_inputs() {
    let value = format!("cma_at_{}", "a".repeat(64));
    assert!(tool_credential(ToolKind::Access, value.as_bytes()));
    assert!(!tool_credential(ToolKind::Channel, value.as_bytes()));
    assert!(tool_conversation("resumeé".as_bytes()));
    assert!(!tool_conversation("resume".as_bytes()));
    let origin = || RelayOrigin { scheme: "https", host: Some("example.test"), username: "", password: None, query: None, fragment: None, path: "/" };
    assert_eq!(tool_binding_admission(origin(), ToolKind::Access, value.as_bytes(), 1, None, Some(b"original")), ToolAdmission::ObserveRequestDigest);
    assert_eq!(tool_binding_admission(origin(), ToolKind::Access, value.as_bytes(), 1, Some(false), None), ToolAdmission::Refused);
    assert_eq!(tool_binding_admission(origin(), ToolKind::Access, value.as_bytes(), 1, Some(true), None), ToolAdmission::Allowed);
    let scope = || ToolScope { runtime: "r", agent: "a", request: "q", fence: 5 };
    assert!(tool_scope_matches(scope(), scope()));
    assert!(!tool_scope_matches(scope(), ToolScope { fence: 4, ..scope() }));
    assert!(tool_rebind_conversation(None, None, b"resume"));
    assert!(!tool_rebind_conversation(None, Some("other"), b"resume"));
}

#[test]
fn tool_conversation_matching_preserves_retained_authority() {
    assert!(tool_retained_conversation_matches(Some("owned"), "owned"));
    assert!(!tool_retained_conversation_matches(Some("owned"), "other"));
    assert!(!tool_retained_conversation_matches(None, "owned"));
    assert!(tool_rebound_conversation_matches(Some("owned"), None, "owned"));
    assert!(tool_rebound_conversation_matches(None, Some("owned"), "owned"));
    assert!(!tool_rebound_conversation_matches(Some("owned"), Some("reopened"), "other"));
    assert!(!tool_rebound_conversation_matches(None, None, "owned"));
}
