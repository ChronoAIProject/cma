//! Public Sandbox adapter compatibility.

use layer3_adapter::RuntimeHandle;

#[path = "boundary/retained_native_identity.rs"]
mod retained_native_identity;

#[path = "boundary/native_home_origin.rs"]
mod native_home_origin;
#[path = "boundary/prompt_permission.rs"]
mod prompt_permission;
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
    let canonical: cma_sandbox_contract::runtime::RuntimeInspection<
        RuntimeHandle,
        layer3_adapter::RuntimeStatus,
    > = inspection;
    let returned: RuntimeInspection = canonical;
    assert_eq!(returned.observation.handle.as_str(), "Opaque Fixture ");
    assert_eq!(returned.status, None);
}

#[test]
fn runtime_handle_keeps_its_provider_parser_and_opaque_serde() {
    use layer3_adapter::{agent_sandbox::native_member_identity as parse, AdapterError};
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

#[test]
fn runtime_handle_borrows_exact_opaque_address() {
    let handle = RuntimeHandle::new(" Mixed case:住所 ");
    let borrowed: &String = std::borrow::Borrow::borrow(&handle);
    assert_eq!(borrowed.as_str(), " Mixed case:住所 ");
    assert_eq!(borrowed.as_str(), handle.as_str());
}

#[test]
fn contract_reexports_and_aliases_keep_the_adapter_item_identities() {
    use cma_sandbox_contract as contract;
    use layer3_adapter::{
        agent_sandbox::{NativeClaimGuardReason, PodBinding, RuntimeCapacityReason},
        owner_protocol::{ReceiverCleanup, ReceiverSettlementFailure},
        runtime_request_audit, sandbox_metrics, DesktopFrame, ModelConnectionServices,
        RuntimeContractMismatch, RuntimeLifecycle, RuntimeStartupFailureClass,
        RuntimeTransitionAction, RuntimeTransitionPermit,
    };

    fn same<T>(_: T, _: T) {}

    same(DesktopFrame::Close, contract::DesktopFrame::Close);
    same(
        ModelConnectionServices::contains,
        contract::agent_provider::ModelConnectionServices::contains,
    );
    same(
        layer3_adapter::reported_tool_exit_code,
        contract::conversation::reported_tool_exit_code,
    );
    same(
        NativeClaimGuardReason::Pending,
        contract::error::NativeClaimGuardReason::Pending,
    );
    same(
        RuntimeCapacityReason::QueueFull,
        contract::error::RuntimeCapacityReason::QueueFull,
    );
    same(
        RuntimeContractMismatch {
            image: "fixture-image".into(),
            expected: "4".into(),
            found: None,
        },
        contract::error::RuntimeContractMismatch {
            image: "fixture-image".into(),
            expected: "4".into(),
            found: None,
        },
    );
    same(
        RuntimeStartupFailureClass::as_str,
        contract::error::RuntimeStartupFailureClass::as_str,
    );
    same(
        Option::<PodBinding>::None,
        Option::<contract::agent_sandbox::model_pod_binding::PodBinding>::None,
    );
    same(
        ReceiverCleanup::Acknowledged,
        contract::owner_protocol::ReceiverCleanup::Acknowledged,
    );
    same(
        ReceiverSettlementFailure::as_str,
        contract::receiver_settlement::ReceiverSettlementFailure::as_str,
    );
    same(
        RuntimeLifecycle::is_running,
        contract::runtime::RuntimeLifecycle::is_running,
    );
    same(sandbox_metrics::label, contract::sandbox_metrics::label);
    same(
        sandbox_metrics::SourceMetric::VolumeUsed,
        contract::sandbox_metrics::SourceMetric::VolumeUsed,
    );
    same(
        sandbox_metrics::RawPhysicalSeries::samples,
        contract::sandbox_metrics::RawPhysicalSeries::samples,
    );
    same(
        runtime_request_audit::record_remove_workspace_attempt,
        contract::runtime_request_audit::record_remove_workspace_attempt,
    );

    let permit: contract::runtime::RuntimeTransitionPermit<RuntimeHandle> =
        RuntimeTransitionPermit {
            runtime: RuntimeHandle::new("fixture-runtime"),
            generation: 2,
            controller_uid: "controller-fixture".into(),
            resource_version: "7".into(),
            operation_id: "op-fixture".into(),
            action: RuntimeTransitionAction::Suspend,
        };
    let returned: RuntimeTransitionPermit = permit;
    assert_eq!(returned.runtime.as_str(), "fixture-runtime");
    assert_eq!(
        returned.action,
        contract::runtime::RuntimeTransitionAction::Suspend
    );
}

#[test]
fn retained_settings_debug_reports_instruction_presence_without_content() {
    use layer3_adapter::{PermissionLevel, ReasoningEffort, RetainedAgentSettings};

    let mut settings = RetainedAgentSettings {
        permission: PermissionLevel::Guarded,
        model: Some("fixture-model".into()),
        reasoning_effort: ReasoningEffort::Low,
        reopened_before_attach: true,
        restart_instructions: None,
    };
    let absent = format!("{settings:?}");
    assert_eq!(
        absent,
        concat!(
            "RetainedAgentSettings { permission: Guarded, model: Some(\"fixture-model\"), ",
            "reasoning_effort: Low, has_restart_instructions: false }",
        ),
    );

    settings.restart_instructions = Some("private fixture instruction".into());
    let present = format!("{settings:?}");
    assert_eq!(
        present,
        absent.replace(
            "has_restart_instructions: false",
            "has_restart_instructions: true"
        ),
    );
    settings.reopened_before_attach = false;
    assert_eq!(format!("{settings:?}"), present);
    assert!(!present.contains("private fixture instruction"));
}

#[path = "boundary/prepared_volume_receipt_boundary.rs"]
mod prepared_volume_receipt_boundary;
mod retained_receiver;
