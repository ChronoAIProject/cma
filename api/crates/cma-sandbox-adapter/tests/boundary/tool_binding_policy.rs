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

#[test]
fn numbered_access_preserves_effect_scope_and_lazy_digest() {
    use cma_sandbox_adapter::tool_binding_policy::*;
    let origin = || cma_sandbox_adapter::provider_relay_policy::RelayOrigin {
        scheme: "https", host: Some("service"), username: "", password: None,
        query: None, fragment: None, path: "/",
    };
    let credential = format!("cma_at_{}", "a".repeat(64));
    assert!(tool_binding_authorized(origin(), ToolKind::Access, credential.as_bytes(), 1, Some(b"owned"), || true));
    assert!(!tool_binding_authorized(origin(), ToolKind::Access, credential.as_bytes(), 0, None, || panic!("missing fence cannot inspect request digest")));
    assert!(!tool_binding_authorized(origin(), ToolKind::Channel, credential.as_bytes(), 1, None, || panic!("wrong channel cannot inspect request digest")));
    assert!(!tool_binding_authorized(origin(), ToolKind::Access, credential.as_bytes(), 1, None, || false));
    assert!(!tool_binding_authorized(origin(), ToolKind::Access, credential.as_bytes(), 1, Some(b"bad\n"), || true));
    let effect = "a".repeat(64);
    assert!(numbered_access_authority(&effect, &effect, "slot", "slot", Some("resume"), Some("resume"), || true));
    assert!(!numbered_access_authority(&effect, &effect, "slot", "foreign", None, None, || panic!("foreign slot cannot inspect request digest")));
    assert!(!numbered_access_authority("invalid", "invalid", "slot", "slot", None, None, || panic!("invalid effect cannot inspect request digest")));
    assert!(!numbered_access_authority(&effect, &effect, "slot", "slot", Some("foreign"), None, || panic!("foreign conversation cannot inspect request digest")));
    assert!(!numbered_access_authority(&effect, &effect, "slot", "slot", None, None, || false));
    assert!(numbered_access_resume_allowed(None, None, None));
    assert!(numbered_access_resume_allowed(Some("retained"), Some("retained"), None));
    assert!(numbered_access_resume_allowed(Some("reopened"), Some("retained"), Some("reopened")));
    assert!(!numbered_access_resume_allowed(Some("foreign"), Some("retained"), Some("reopened")));
}

#[test]
fn numbered_startup_refuses_forged_or_stale_authority() {
    use cma_sandbox_adapter::tool_binding_policy::{numbered_access_startup_admission as decide, NumberedStartupFacts::*, NumberedStartupPlan::*};
    assert_eq!(decide(SuppliedTool(true)), Refuse);
    assert_eq!(decide(SuppliedTool(false)), Continue);
    assert_eq!(decide(SourceAndAttachment { source: false, attachment: true }), Skip);
    assert_eq!(decide(SourceAndAttachment { source: true, attachment: false }), Skip);
    assert_eq!(decide(SourceAndAttachment { source: true, attachment: true }), Continue);
    assert_eq!(decide(MatchingAuthority(false)), Refuse);
    assert_eq!(decide(OwnCredential(true)), Skip);
    assert_eq!(decide(Provenance(false)), Refuse);
    assert_eq!(decide(Binding(false)), Skip);
    assert_eq!(decide(MatchingConversation(false)), Refuse);
    assert_eq!(decide(MatchingConversation(true)), Continue);
}
