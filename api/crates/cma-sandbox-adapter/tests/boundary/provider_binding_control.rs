use cma_runtime_wire::{
    agent::SkillArchive,
    runtime::RuntimeHandle,
    runtime_failure::capacity::RuntimeWorkloadClass,
    wire::{RequestFrame, ResponseFrame, WireFailure, WireOperation},
};
use cma_sandbox_adapter::{
    hosted_provider_backend::*, hosted_provider_backend_policy::*,
    hosted_provider_binding_state::*, hosted_provider_control::*, provider_model::*,
};
use http::StatusCode;

#[test]
fn original_binding_and_reply_rules() {
    assert!(binding_identity_matches("sandbox", "sandbox"));
    assert!(!binding_identity_matches("sandbox", "foreign"));
    assert!(native_binding_digest_allowed(&[b'A'; 64]));
    assert!(native_binding_digest_allowed(&[b'f'; 64]));
    assert!(!native_binding_digest_allowed(&[b'0'; 63]));
    let mut late = [b'a'; 64];
    late[63] = b'G';
    assert!(!native_binding_digest_allowed(&late));
    assert_eq!(fields_to_redact(Some("failure"), 0), None);
    assert_eq!(fields_to_redact(Some("failure"), 1), Some("failure"));
    assert_eq!(control_request_class(true), RuntimeWorkloadClass::Control);
    assert_eq!(control_request_class(false), RuntimeWorkloadClass::Ordinary);
    assert_eq!(
        created_runtime_choice("runtime", None),
        CreatedRuntimeChoice::Created
    );
    assert_eq!(
        created_runtime_choice("runtime", Some("runtime")),
        CreatedRuntimeChoice::Reconciled
    );
    assert_eq!(
        created_runtime_choice("runtime", Some("other")),
        CreatedRuntimeChoice::Refuse
    );
    assert!(contains_provider_sandbox(&["a", "b", "sandbox"], "sandbox"));
    assert!(!contains_provider_sandbox(&["a", "b"], "sandbox"));
}

#[test]
fn actual_control_refusal_redacts_only_the_original_token() {
    let response = ResponseFrame::Failure(WireFailure {
        operation: WireOperation::Resources,
        code: "fixture-token code".into(),
        detail: "detail fixture-token".into(),
        retryable: false,
    });
    let bytes = serde_json::to_vec(&response).unwrap();
    let result = decode_native_control_reply(StatusCode::OK, &bytes, "fixture-token").unwrap();
    let ResponseFrame::Failure(result) = result else {
        panic!("expected typed failure")
    };
    assert_eq!(result.code, "[redacted] code");
    assert_eq!(result.detail, "detail [redacted]");
    assert_eq!(
        decode_native_control_reply(StatusCode::OK, &bytes, "").unwrap(),
        response
    );
    assert_eq!(
        request_capacity_class(&RequestFrame::Resources),
        RuntimeWorkloadClass::Ordinary
    );
    let cache = RequestFrame::CacheSkillArchive(SkillArchive {
        sha256: "a".repeat(64),
        bytes: vec![],
    });
    assert_eq!(
        request_capacity_class(&cache),
        RuntimeWorkloadClass::Control
    );
}

#[test]
fn actual_provider_state_checks_creator_and_all_inventory_rows() {
    use cma_sandbox_contract::runtime::{RuntimeLifecycle, RuntimeObservation};
    let request: ProviderSandboxRequest = serde_json::from_value(serde_json::json!({
        "image": {"uri":"fixture"}, "entrypoint":[], "env":{}, "resourceLimits":{}, "timeout": null, "metadata": {"cma/control-plane":"ours"}, "volumes":[]
    })).unwrap();
    assert!(creator_matches(&request, "ours"));
    assert!(!creator_matches(&request, "other"));
    let row = |sandbox: &str| RuntimeObservation {
        sandbox_id: sandbox.into(),
        generation: 7,
        handle: RuntimeHandle::new(sandbox),
        image_sha256: String::new(),
        spec_fingerprint: String::new(),
        runtime_contract: String::new(),
        lifecycle: RuntimeLifecycle {
            state: "running".into(),
            reason: None,
        },
    };
    assert!(inventory_contains_sandbox(
        &[row("other"), row("ours")],
        "ours"
    ));
    assert!(!inventory_contains_sandbox(&[row("other")], "ours"));
}
