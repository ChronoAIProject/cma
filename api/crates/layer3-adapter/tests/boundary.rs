//! Public Sandbox adapter compatibility.

use layer3_adapter::RuntimeHandle;

#[path = "boundary/sandbox_contract_compatibility.rs"]
mod sandbox_contract_compatibility;
#[path = "boundary/sandbox_decisions.rs"]
mod sandbox_decisions;
#[path = "boundary/sandbox_metrics_export.rs"]
mod sandbox_metrics_export;
#[path = "boundary/sandbox_metrics_selection.rs"]
mod sandbox_metrics_selection;
#[path = "boundary/sandbox_raw_series.rs"]
mod sandbox_raw_series;
#[path = "boundary/sandbox_values.rs"]
mod sandbox_values;
#[path = "boundary/workspace_audit.rs"]
mod workspace_audit;

#[test]
fn fenced_and_inspection_values_keep_the_concrete_adapter_paths() {
    use layer3_adapter::{
        wire::{FencedReceipt, FencedRequest},
        RuntimeInspection, RuntimeLifecycle, RuntimeObservation,
    };
    use serde_json::json;

    let request: FencedRequest<u64> = FencedRequest::new(3, 9);
    assert_eq!(
        serde_json::to_value(request).unwrap(),
        json!({"authority_fence": 3, "request": 9})
    );
    let retired: FencedReceipt<u64> = FencedReceipt::new(4, 10);
    assert_eq!(
        serde_json::to_value(retired).unwrap(),
        json!({"authority_fence": 4, "receipt": 10})
    );

    let inspection = RuntimeInspection {
        observation: RuntimeObservation {
            sandbox_id: "sandbox-fixture".into(),
            generation: 3,
            handle: RuntimeHandle("Opaque Fixture ".into()),
            image_sha256: "image-fixture".into(),
            spec_fingerprint: "spec-fixture".into(),
            runtime_contract: "4".into(),
            lifecycle: RuntimeLifecycle {
                state: "running".into(),
                reason: None,
            },
        },
        status: None,
    };
    let returned: RuntimeInspection = inspection;
    assert_eq!(returned.observation.handle.as_str(), "Opaque Fixture ");
    assert_eq!(returned.status, None);
}

#[test]
fn runtime_handle_keeps_its_inherent_provider_parser_and_opaque_serde() {
    use layer3_adapter::{AdapterError, Result};
    let parse: fn(&RuntimeHandle) -> Result<Option<(&str, &str)>> =
        RuntimeHandle::native_member_identity;
    let member = RuntimeHandle::new("agent-sandbox:member-fixture:uid-fixture");
    assert_eq!(parse(&member), Ok(Some(("member-fixture", "uid-fixture"))));
    let other = RuntimeHandle("Opaque Fixture ".into());
    assert_eq!(parse(&other), Ok(None));
    assert_eq!(
        serde_json::to_string(&other).unwrap(),
        r#""Opaque Fixture ""#
    );
    assert_eq!(
        serde_json::from_str::<RuntimeHandle>(r#""Opaque Fixture ""#).unwrap(),
        other
    );
    for (value, message) in [
        (
            "agent-sandbox:member-fixture",
            "invalid agent-sandbox runtime handle",
        ),
        (
            "agent-sandbox:Member:uid-fixture",
            "invalid Sandbox name or UID",
        ),
        (
            "agent-sandbox:member-fixture:uid:extra",
            "invalid Sandbox name or UID",
        ),
    ] {
        assert_eq!(
            parse(&RuntimeHandle::new(value)),
            Err(AdapterError::Rejected(message.into()))
        );
    }
}
