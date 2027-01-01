use cma_sandbox_ops::reconciliation_direct_attempt_rules::DirectStoreFailure;
use std::sync::Mutex;

use cma_sandbox_ops::{
    unpublished_recovery_rules::*,
    unpublished_recovery_source::{verify_source, verify_source_after},
};
use layer3_adapter::{
    AdapterCapabilities, AdapterError, AgentOpenRequest, ConversationChannel, ConversationUpdate,
    HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeStore, ResourceReading,
    Result, RuntimeAdoptionRequest, RuntimeHandle, RuntimeInspection, RuntimeLifecycle,
    RuntimeObservation, RuntimeRecoveryInspectionRequest, RuntimeStatusRequest, SandboxAdapter,
    SandboxSpec,
};

#[test]
fn recovery_source_binding_rule() {
    let matches = |runtime, generation, boot, sandbox| {
        recovery_source_binding(
            runtime, "runtime", generation, 3, boot, "boot", sandbox, "sandbox",
        )
    };
    assert!(matches("runtime", Some(3), Some("boot"), "sandbox"));
    assert!(!matches("runtime", Some(3), None, "sandbox"));
    assert!(!matches("runtime", Some(3), Some("different"), "sandbox"));
    assert!(!matches("runtime", None, Some("boot"), "sandbox"));
    assert!(!matches("runtime", Some(2), Some("boot"), "sandbox"));
    assert!(!matches("other", Some(3), Some("boot"), "sandbox"));
    assert!(!matches("runtime", Some(3), Some("boot"), "other"));
}

#[test]
fn recovery_source_observation_rule() {
    let matches = |runtime, generation, sandbox, running| {
        recovery_source_observation(
            runtime, "runtime", generation, 3, sandbox, "sandbox", running,
        )
    };
    assert!(matches("runtime", 3, "sandbox", true));
    assert!(!matches("runtime", 3, "sandbox", false));
    assert!(!matches("runtime", 2, "sandbox", true));
    assert!(!matches("other", 3, "sandbox", true));
    assert!(!matches("runtime", 3, "other", true));
}

#[test]
fn recovery_source_home_rule() {
    assert!(recovery_source_home("home", "home"));
    assert!(!recovery_source_home("other", "home"));
}

#[test]
fn recovery_source_status_rule() {
    use RecoverySourceStatus::*;
    assert_eq!(recovery_source_status("boot", "boot", false), Ready);
    assert_eq!(recovery_source_status("boot", "boot", true), RestorePending);
    assert_eq!(
        recovery_source_status("replacement", "boot", true),
        BootMismatch
    );
}

#[test]
fn legacy_recovery_age_rule() {
    assert!(legacy_recovery_aged(100, 40));
    assert!(!legacy_recovery_aged(99, 40));
    assert!(!legacy_recovery_aged(39, 40));
    assert!(!legacy_recovery_aged(u64::MAX, u64::MAX - 59));
    assert!(legacy_recovery_aged(u64::MAX, u64::MAX - 60));
}

#[test]
fn empty_recovery_evidence_rule() {
    assert!(empty_recovery_evidence(true, 0));
    assert!(!empty_recovery_evidence(true, 1));
    assert!(!empty_recovery_evidence(false, 0));
}

#[test]
fn receiver_context_current_rule() {
    assert!(receiver_context_current(true, 100, 100));
    assert!(receiver_context_current(true, 100, 101));
    assert!(!receiver_context_current(true, 100, 99));
    assert!(!receiver_context_current(false, 100, 101));
}

#[test]
fn receiver_lease_live_rule() {
    assert!(receiver_lease_live(99, 100));
    assert!(!receiver_lease_live(100, 100));
    assert!(!receiver_lease_live(101, 100));
}

#[test]
fn revive_custody_estimate_rule() {
    assert_eq!(revive_custody_estimate(100, 9, 111, 110), Some(109));
    assert_eq!(revive_custody_estimate(100, 10, 111, 110), None);
    assert_eq!(revive_custody_estimate(100, 10, 110, 111), None);
    assert_eq!(
        revive_custody_estimate(i64::MAX - 2, 3, i64::MAX, i64::MAX),
        None
    );
    assert_eq!(
        revive_custody_estimate(i64::MIN, -1, 100, 100),
        Some(i64::MIN)
    );
}

struct RecordingSource {
    inspection: RuntimeInspection,
    quiescence_error: Option<AdapterError>,
    inspection_error: Option<AdapterError>,
    calls: Mutex<Vec<&'static str>>,
}

#[async_trait::async_trait]
impl HomeVolumeStore for RecordingSource {
    async fn inventory(&self) -> Result<Vec<HomeVolumeAttachment>> {
        panic!("source verification does not list Home volumes")
    }

    async fn prepare(&self, _: &HomeVolumeRequest) -> Result<HomeVolumeReceipt> {
        panic!("source verification does not prepare Home volumes")
    }

    async fn verify(&self, attachment: &HomeVolumeAttachment) -> Result<()> {
        assert_eq!(attachment.receipt.storage_reference, "original-home");
        assert_eq!(attachment.receipt.storage_generation, "original-volume");
        self.calls.lock().unwrap().push("verify-home");
        Ok(())
    }

    async fn remove(&self, _: &HomeVolumeRequest, _: Option<&HomeVolumeReceipt>) -> Result<()> {
        panic!("source verification does not release Home volumes")
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for RecordingSource {
    fn runtime_recovery(&self) -> Option<&dyn layer3_adapter::RuntimeRecovery> {
        Some(self)
    }

    async fn prepare_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        operation_id: &str,
        action: layer3_adapter::RuntimeTransitionAction,
    ) -> Result<layer3_adapter::RuntimeTransitionPermit> {
        assert_eq!(request.handle.as_str(), "runtime-old");
        assert_eq!(action, layer3_adapter::RuntimeTransitionAction::Suspend);
        self.calls.lock().unwrap().push("prepare");
        Ok(layer3_adapter::RuntimeTransitionPermit {
            runtime: request.handle.clone(),
            generation: request.generation,
            controller_uid: "controller".into(),
            resource_version: "version".into(),
            operation_id: operation_id.into(),
            action,
        })
    }

    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    fn home_volumes(&self) -> Option<&dyn HomeVolumeStore> {
        Some(self)
    }

    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<Option<RuntimeInspection>> {
        assert_eq!(request.handle.as_str(), "runtime-old");
        assert_eq!(request.generation, 1);
        self.calls.lock().unwrap().push("inspect-runtime");
        Ok(Some(self.inspection.clone()))
    }

    async fn provision(&self, _: &SandboxSpec) -> Result<RuntimeHandle> {
        panic!("source verification does not provision")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        panic!("source verification does not reconnect")
    }

    async fn resources(&self, _: &RuntimeHandle) -> Result<ResourceReading> {
        panic!("source verification does not read usage")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
        panic!("source verification does not tear down the runtime")
    }
}

#[tokio::test]
async fn source_verification_keeps_exact_read_order() {
    let (sandbox, status) = super::runtime_authority_fixture();
    let mut source = RuntimeRecoveryInspectionRequest {
        runtime: RuntimeHandle::new("runtime-old"),
        identity: RuntimeStatusRequest {
            sandbox_id: "sbx_authority".into(),
            generation: 1,
            home_identity: status.home_identity.clone(),
        },
        boot_id: status.boot_id.clone(),
        conversations: vec![],
    };
    let mut adapter = RecordingSource {
        inspection: RuntimeInspection {
            observation: RuntimeObservation {
                sandbox_id: "sbx_authority".into(),
                generation: 1,
                handle: source.runtime.clone(),
                image_sha256: String::new(),
                spec_fingerprint: String::new(),
                runtime_contract: String::new(),
                lifecycle: RuntimeLifecycle {
                    state: "Running".into(),
                    reason: None,
                },
            },
            status: Some(status),
        },
        quiescence_error: None,
        inspection_error: None,
        calls: Mutex::new(Vec::new()),
    };
    verify_source(&adapter, &sandbox, &source, "fixture")
        .await
        .unwrap();
    assert_eq!(
        adapter.calls.get_mut().unwrap().as_slice(),
        ["verify-home", "inspect-runtime", "verify-home"]
    );
    adapter.calls.get_mut().unwrap().clear();
    adapter.inspection.status.as_mut().unwrap().boot_id = "b".repeat(32);
    assert!(
        matches!(verify_source_after(&adapter, &sandbox, &source, "fixture").await,
        Err(AdapterError::Rejected(detail)) if detail == "retained recovery runtime or home authority changed")
    );
    assert_eq!(
        adapter.calls.get_mut().unwrap().as_slice(),
        ["verify-home", "inspect-runtime"]
    );
    adapter.calls.get_mut().unwrap().clear();
    source.identity.home_identity = "z".repeat(43);
    assert!(
        matches!(verify_source(&adapter, &sandbox, &source, "fixture").await,
        Err(AdapterError::Rejected(detail)) if detail == "retained recovery runtime or home authority changed")
    );
    assert!(adapter.calls.get_mut().unwrap().is_empty());
}

#[test]
fn recovery_diagnostic_matches_rule() {
    assert!(recovery_diagnostic_matches(Some("owner"), "owner"));
    assert!(!recovery_diagnostic_matches(Some("other"), "owner"));
    assert!(!recovery_diagnostic_matches(None, "owner"));
}

#[test]
fn observe_legacy_recovery_generation_rule() {
    assert_eq!(observe_legacy_recovery_generation(true, 17), Some(17));
    assert_eq!(observe_legacy_recovery_generation(false, 17), None);
}

#[test]
fn recovery_without_agents_rule() {
    assert!(recovery_without_agents(0));
    assert!(!recovery_without_agents(1));
    assert!(!recovery_without_agents(usize::MAX));
}

#[test]
fn recovery_conversation_id_rule() {
    let original = String::from("original");
    let result = recovery_conversation_id(Some(original.as_str())).unwrap();
    assert!(std::ptr::eq(result, original.as_str()));
    assert_eq!(recovery_conversation_id(None), Err(()));
}

#[test]
fn recovery_proof_diagnostic_rule() {
    use RecoveryProofDiagnostic::{Ineligible, Success, Unavailable};
    assert_eq!(recovery_proof_diagnostic(None), Success);
    assert_eq!(
        recovery_proof_diagnostic(Some(DirectStoreFailure::Unavailable)),
        Unavailable
    );
    for other in [
        DirectStoreFailure::Conflict,
        DirectStoreFailure::Missing,
        DirectStoreFailure::Other,
    ] {
        assert_eq!(recovery_proof_diagnostic(Some(other)), Ineligible);
    }
}

#[async_trait::async_trait]
impl layer3_adapter::RuntimeRecovery for RecordingSource {
    async fn inspect_recovery(
        &self,
        _: &RuntimeRecoveryInspectionRequest,
    ) -> std::result::Result<
        layer3_adapter::RuntimeRecoveryInspection,
        layer3_adapter::RuntimeRecoveryInspectionError,
    > {
        panic!("an admitted recovery does not create a new provider plan")
    }

    async fn inspect_nonexecuting_recovery(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<Option<layer3_adapter::RuntimeRecoveryInspection>> {
        self.inspection_error.as_ref().map_or(Ok(None), |error| {
            assert_eq!(request.handle.as_str(), "agent-sandbox:member:member-uid");
            assert_eq!(request.generation, 1);
            self.calls.lock().unwrap().push("inspect-nonexecuting");
            Err(error.clone())
        })
    }

    async fn verify_nonexecuting_recovery(
        &self,
        request: &layer3_adapter::NonexecutingRecoveryVerification,
    ) -> Result<()> {
        assert_eq!(request.source.handle.as_str(), "runtime-old");
        assert_eq!(request.source.generation, 1);
        assert_eq!(request.provider_plan, serde_json::json!({"fixture": true}));
        self.calls.lock().unwrap().push("verify-nonexecuting");
        self.quiescence_error.clone().map_or(Ok(()), Err)
    }

    async fn quiesce_recovery(
        &self,
        request: &layer3_adapter::RuntimeRecoveryQuiescenceRequest,
    ) -> Result<layer3_adapter::RuntimeRecoveryQuiescence> {
        assert_eq!(request.source.runtime.as_str(), "runtime-old");
        assert_eq!(request.source.identity.generation, 1);
        assert_eq!(request.source.boot_id, "a".repeat(32));
        assert_eq!(request.operation_id, "image-update");
        assert_eq!(request.provider_plan, serde_json::json!({"fixture": true}));
        self.calls.lock().unwrap().push("quiesce");
        self.quiescence_error.clone().map_or_else(
            || Ok(layer3_adapter::RuntimeRecoveryQuiescence { histories: vec![] }),
            Err,
        )
    }
}

fn original_runtime(
    op_kind: &str,
    phase: &str,
) -> (
    layer2_core::sandbox::Sandbox,
    RecordingSource,
    cma_operation_runner::fenced_timeout::OperationContext,
) {
    use cma_operation_runner::fenced_timeout::{
        OperationContext, OperationResource, ProviderObjectVersion, QuiescenceTarget,
    };
    use layer2_core::sandbox::{SandboxHomeRecovery, SandboxStatus};

    let (mut sandbox, status) = super::runtime_authority_fixture();
    let lease = serde_json::from_value(serde_json::json!({
        "op_id": "image-update",
        "op_kind": op_kind,
        "op_fence": 7,
        "owner_member": "member",
        "lease_until_ms": 100,
        "deadline_at_ms": 500,
        "phase": phase
    }))
    .unwrap();
    let context = OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 2,
        runtime_generation: 1,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "allocation".into(),
            claim: Some(ProviderObjectVersion {
                uid: "claim".into(),
                resource_version: "7".into(),
            }),
            controller: Some(ProviderObjectVersion {
                uid: "controller".into(),
                resource_version: "4".into(),
            }),
        },
    };
    sandbox.status = if op_kind == "revive_sandbox" {
        SandboxStatus::Reviving
    } else {
        SandboxStatus::Rotating
    };
    sandbox.hydrate_operation_lease(Some(context.lease.clone()));
    sandbox.lifecycle.suspended_runtime = sandbox.runtime.take().map(Box::new);
    sandbox.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: status.home_identity.clone(),
        source_generation: 1,
        resume_pause: None,
    }));
    let adapter = RecordingSource {
        inspection: RuntimeInspection {
            observation: RuntimeObservation {
                sandbox_id: sandbox.id.to_string(),
                generation: 1,
                handle: RuntimeHandle::new("runtime-old"),
                image_sha256: String::new(),
                spec_fingerprint: String::new(),
                runtime_contract: String::new(),
                lifecycle: RuntimeLifecycle {
                    state: "Running".into(),
                    reason: None,
                },
            },
            status: Some(status),
        },
        quiescence_error: None,
        inspection_error: None,
        calls: Mutex::new(Vec::new()),
    };
    (sandbox, adapter, context)
}

#[tokio::test]
async fn recovery_preserves_the_original_provider_error() {
    use cma_sandbox_ops::unpublished_recovery::UnpublishedRuntimeRecovery;
    use layer2_core::sandbox::{
        store::SandboxStoreError, SandboxStatus, SandboxUnpublishedRecoverySnapshot,
        SandboxUnpublishedRecoveryVerifier, TypedFailure,
    };
    use std::sync::Arc;

    let (mut sandbox, _) = super::runtime_authority_fixture();
    super::runtime_mapping::add_pool_home(&mut sandbox);
    let home = sandbox.lifecycle.home.as_mut().unwrap();
    let claim = home
        .receipt
        .as_ref()
        .unwrap()
        .native_authority
        .as_ref()
        .unwrap()
        .claim
        .clone();
    let pool = home.native_pool.as_mut().unwrap();
    pool.request = claim.request.clone();
    pool.claim = Some(claim);
    let binding = sandbox.runtime.as_mut().unwrap();
    binding.runtime_id = "agent-sandbox:member:member-uid".into();
    binding.runtime_version = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    sandbox.status = SandboxStatus::Failed;
    sandbox.failure = Some(TypedFailure {
        class: "restore_failed".into(),
        detail: "fixture".into(),
    });
    let snapshot = SandboxUnpublishedRecoverySnapshot {
        sandbox,
        agents: vec![],
        workspaces: vec![],
    };
    snapshot.validate().unwrap();

    for error in [
        AdapterError::Unavailable("provider read interrupted".into()),
        AdapterError::Rejected("provider refused the exact read".into()),
    ] {
        let (_, mut adapter, _) = original_runtime("update_sandbox_image", "executing");
        let expected = error.to_string();
        adapter.inspection_error = Some(error);
        let adapter = Arc::new(adapter);
        let verifier = UnpublishedRuntimeRecovery::new(adapter.clone(), "mapping-test".into());
        assert!(matches!(
            verifier.verify(&snapshot).await,
            Err(SandboxStoreError::Unavailable(text)) if text == expected
        ));
        assert_eq!(
            adapter.calls.lock().unwrap().as_slice(),
            ["inspect-nonexecuting"],
        );
    }
}

fn unsettled_recovery_fixture(
    boot_bound: bool,
) -> (layer2_core::sandbox::Sandbox, RecordingSource) {
    use layer2_core::sandbox::{
        SandboxRotationIdentity, SandboxUnpublishedRecoveryProof, SandboxUnpublishedRecoveryState,
    };

    let (mut sandbox, adapter, ctx) = original_runtime("update_sandbox_image", "executing");
    let status = adapter.inspection.status.as_ref().unwrap();
    let plan = serde_json::json!({"fixture": true});
    let digest = SandboxUnpublishedRecoveryProof::provider_plan_digest(&plan).unwrap();
    let boot = boot_bound.then(|| status.boot_id.clone());
    let state = SandboxUnpublishedRecoveryState {
        operation_id: ctx.lease.op_id,
        admitted_at: "2026-09-05T00:00:00Z".into(),
        identity: SandboxRotationIdentity::capture(&sandbox, &[]).unwrap(),
        reserved_predecessor: None,
        proof: Box::new(SandboxUnpublishedRecoveryProof {
            sandbox_id: sandbox.id.clone(),
            runtime_id: "runtime-old".into(),
            runtime_generation: 1,
            reserved_provision: None,
            observed_provision_generation: None,
            home_identity: status.home_identity.clone(),
            boot_id: boot,
            runtime_process_absent: !boot_bound,
            requires_native_quiescence: true,
            provider_plan_sha256: digest,
            provider_plan: plan,
            conversations: vec![],
        }),
        quiescence: None,
    };
    state.validate_for(&sandbox).unwrap();
    sandbox.lifecycle.unpublished_recovery = Some(Box::new(state));
    (sandbox, adapter)
}

#[tokio::test]
async fn quiescence_receipt_keeps_original_read_order() {
    use cma_sandbox_ops::worker::lifecycle::unpublished_recovery::quiescence_receipt;
    use layer2_core::sandbox::SandboxStoreError;
    use std::time::{Duration, SystemTime};

    const COMPLETED: &str = "2026-09-06T00:00:00Z";
    for boot_bound in [true, false] {
        let (mut sandbox, adapter) = unsettled_recovery_fixture(boot_bound);
        let proof = &sandbox
            .lifecycle
            .unpublished_recovery
            .as_ref()
            .unwrap()
            .proof;
        let status = adapter.inspection.status.as_ref().unwrap();
        let boot = proof.boot_id.clone();
        let digest = proof.provider_plan_sha256.clone();
        let now = SystemTime::UNIX_EPOCH
            + Duration::from_secs(layer2_core::seconds_from_rfc3339(COMPLETED).unwrap());
        let receipt = quiescence_receipt(
            &adapter,
            "fixture",
            &sandbox,
            now,
            || async {
                adapter.calls.lock().unwrap().push("snapshot");
                Ok(true)
            },
            async {
                adapter.calls.lock().unwrap().push("roster");
                Ok(vec![])
            },
            async {
                adapter.calls.lock().unwrap().push("claim");
                Ok(())
            },
        )
        .await
        .unwrap();
        assert_eq!(receipt.operation_id, "image-update");
        assert_eq!(receipt.runtime_id, "runtime-old");
        assert_eq!(receipt.runtime_generation, 1);
        assert_eq!(receipt.home_identity, status.home_identity);
        assert_eq!(receipt.boot_id, boot);
        assert_eq!(receipt.provider_plan_sha256, digest);
        assert!(receipt.runtime_process_absent);
        assert!(receipt.conversations.is_empty());
        assert_eq!(receipt.completed_at, COMPLETED);
        let expected: &[&str] = if boot_bound {
            &[
                "snapshot",
                "verify-home",
                "inspect-runtime",
                "verify-home",
                "snapshot",
                "claim",
                "quiesce",
                "verify-home",
                "inspect-runtime",
                "verify-home",
            ]
        } else {
            &[
                "snapshot",
                "roster",
                "snapshot",
                "claim",
                "verify-nonexecuting",
            ]
        };
        assert_eq!(*adapter.calls.lock().unwrap(), expected);
        adapter.calls.lock().unwrap().clear();
        sandbox
            .lifecycle
            .unpublished_recovery
            .as_mut()
            .unwrap()
            .quiescence = Some(receipt);
        let refused = quiescence_receipt(
            &adapter,
            "fixture",
            &sandbox,
            now,
            || async { panic!("settled receipt must refuse before a Store read") },
            async { panic!("settled receipt must refuse before a roster read") },
            async { panic!("settled receipt must refuse before a custody read") },
        )
        .await;
        assert!(matches!(refused, Err(SandboxStoreError::Conflict)));
        assert!(adapter.calls.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn quiescence_receipt_maps_provider_failures() {
    use cma_sandbox_ops::worker::lifecycle::unpublished_recovery::quiescence_receipt;
    use layer2_core::sandbox::SandboxStoreError;
    use std::time::SystemTime;

    for boot_bound in [true, false] {
        for (provider_error, expected) in [
            (
                AdapterError::Unavailable("provider temporarily unavailable".into()),
                SandboxStoreError::Unavailable("original runtime quiescence is incomplete".into()),
            ),
            (
                AdapterError::Rejected("provider refused recovery".into()),
                SandboxStoreError::Corrupt(
                    "original runtime recovery evidence requires external action".into(),
                ),
            ),
        ] {
            let (sandbox, mut adapter) = unsettled_recovery_fixture(boot_bound);
            adapter.quiescence_error = Some(provider_error);
            let failure = quiescence_receipt(
                &adapter,
                "fixture",
                &sandbox,
                SystemTime::UNIX_EPOCH,
                || async {
                    adapter.calls.lock().unwrap().push("snapshot");
                    Ok(true)
                },
                async {
                    adapter.calls.lock().unwrap().push("roster");
                    Ok(vec![])
                },
                async {
                    adapter.calls.lock().unwrap().push("claim");
                    Ok(())
                },
            )
            .await
            .unwrap_err();
            match (failure, expected) {
                (
                    SandboxStoreError::Unavailable(actual),
                    SandboxStoreError::Unavailable(expected),
                )
                | (SandboxStoreError::Corrupt(actual), SandboxStoreError::Corrupt(expected)) => {
                    assert_eq!(actual, expected);
                }
                other => panic!("unexpected provider-to-Store disposition: {other:?}"),
            }
            let calls: &[&str] = if boot_bound {
                &[
                    "snapshot",
                    "verify-home",
                    "inspect-runtime",
                    "verify-home",
                    "snapshot",
                    "claim",
                    "quiesce",
                ]
            } else {
                &[
                    "snapshot",
                    "roster",
                    "snapshot",
                    "claim",
                    "verify-nonexecuting",
                ]
            };
            assert_eq!(*adapter.calls.lock().unwrap(), calls);
        }
    }
}

#[test]
fn restore_pin_uses_the_original_record_and_operation() {
    use cma_sandbox_ops::worker::lifecycle::unpublished_recovery::retained_revive_has_restore_pin;
    use layer2_core::sandbox::{SandboxHomeRestore, SandboxHomeRestoreReceipt};

    const AT: &str = "2026-09-06T00:00:00Z";
    let (mut sandbox, _, ctx) = original_runtime("revive_sandbox", "fencing_rollback");
    assert!(!retained_revive_has_restore_pin(&sandbox, &ctx));

    let pin: SandboxHomeRestore = serde_json::from_value(serde_json::json!({
        "restore_id": "restore-example",
        "backup_id": "hb-example",
        "operation_id": "prior-restore",
        "requested_at": AT,
        "requested_by": "operator-example",
        "key_sha256": "a".repeat(64),
        "evidence": {"kind": "gone", "observed_at": AT},
    }))
    .unwrap();
    let home = sandbox.retained_home_recovery().unwrap();
    let receipt = SandboxHomeRestoreReceipt {
        inventory_sha256: "b".repeat(64),
        restored_to: AT.into(),
        completed_at: AT.into(),
        home_identity: home.home_identity.clone(),
        source_generation: home.source_generation,
        covered_agents: vec![],
        uncovered_agents: vec![],
        missing_workspaces: vec![],
        missing_worktrees: vec![],
        removed_agent_homes: vec![],
        removed_worktrees: vec![],
    };
    sandbox.lifecycle.home_restore = Some(Box::new(pin));
    assert!(retained_revive_has_restore_pin(&sandbox, &ctx));
    sandbox
        .lifecycle
        .home_restore
        .as_mut()
        .unwrap()
        .operation_id = ctx.lease.op_id.clone();
    assert!(retained_revive_has_restore_pin(&sandbox, &ctx));
    sandbox.lifecycle.home_restore.as_mut().unwrap().receipt = Some(receipt);
    assert!(retained_revive_has_restore_pin(&sandbox, &ctx));
    sandbox
        .lifecycle
        .home_restore
        .as_mut()
        .unwrap()
        .operation_id = "prior-restore".into();
    assert!(!retained_revive_has_restore_pin(&sandbox, &ctx));
}

#[tokio::test]
async fn rollback_permit_keeps_exact_placement_order() {
    use cma_operation_runner::fenced_timeout::Confirmed;
    use cma_sandbox_ops::{
        runtime_attachment::retained_runtime_request,
        worker::lifecycle::unpublished_recovery::retained_revive_rollback_permit,
    };

    let (sandbox, adapter, ctx) = original_runtime("revive_sandbox", "fencing_rollback");
    let source = retained_runtime_request(
        &sandbox,
        sandbox.retained_runtime_binding().unwrap(),
        "fixture",
    )
    .unwrap();
    let store = |permit: layer3_adapter::RuntimeTransitionPermit| async {
        adapter.calls.lock().unwrap().push("store");
        assert_eq!(
            permit.operation_id,
            ctx.keys()
                .supervisor_operation_key("revive.rollback_suspend")
                .as_str()
        );
        assert_eq!(permit.resource_version, "version");
        Ok(Confirmed::Replayed(Some(permit)))
    };
    let receipt = retained_revive_rollback_permit(
        &adapter,
        &ctx,
        &source,
        || {
            adapter.calls.lock().unwrap().push("placement");
            Ok(true)
        },
        store,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(receipt.controller_uid, "controller");
    assert_eq!(
        *adapter.calls.lock().unwrap(),
        ["placement", "prepare", "placement", "store"]
    );

    adapter.calls.lock().unwrap().clear();
    let refused = retained_revive_rollback_permit(
        &adapter,
        &ctx,
        &source,
        || {
            let mut calls = adapter.calls.lock().unwrap();
            calls.push("placement");
            Ok(calls.len() == 1)
        },
        async |_| panic!("lost placement must refuse before persisting the permit"),
    )
    .await
    .unwrap();
    assert!(refused.is_none());
    assert_eq!(
        *adapter.calls.lock().unwrap(),
        ["placement", "prepare", "placement"]
    );
}

#[tokio::test]
async fn rollback_receipt_requires_exact_allocation() {
    use cma_operation_runner::fenced_timeout::{
        revive::{ReviveRollbackPort, ReviveStopAuthority},
        Confirmed, OperationContext, QuiescenceTarget,
    };
    use cma_sandbox_ops::worker::lifecycle::unpublished_recovery::fence_retained_revive_for_rollback;

    struct OriginalStopped<'a> {
        ctx: &'a OperationContext,
        calls: Mutex<Vec<&'static str>>,
    }

    impl ReviveStopAuthority for OriginalStopped<'_> {
        fn rollback_context(&self) -> &OperationContext {
            self.ctx
        }
    }

    impl ReviveRollbackPort for OriginalStopped<'_> {
        type Target = RuntimeAdoptionRequest;
        type Permit = ();
        type Error = AdapterError;

        async fn read_resume_permit(&self) -> Result<Confirmed<Option<()>>> {
            self.calls.lock().unwrap().push("permit");
            Ok(Confirmed::Applied(None))
        }

        async fn fence_resume(&self, _: &Self::Target, _: ()) -> Result<bool> {
            panic!("no Resume permit")
        }

        async fn verify_suspended(&self, original: &Self::Target) -> Result<()> {
            assert_eq!(original.handle.as_str(), "runtime-old");
            assert_eq!(original.generation, 1);
            self.calls.lock().unwrap().push("verify");
            Ok(())
        }

        fn replacement(&self, _: &Self::Target) -> Self::Target {
            panic!("original already stopped")
        }
        async fn reserve_suspend(&self, _: &Self::Target) -> Result<Option<()>> {
            panic!("original already stopped")
        }
        fn check_rollback_placement(&self) -> Result<bool> {
            panic!("original already stopped")
        }
        async fn stop_replacement(&self, _: &Self::Target, _: ()) -> Result<()> {
            panic!("original already stopped")
        }
    }

    let (sandbox, _, ctx) = original_runtime("revive_sandbox", "fencing_rollback");
    let port = OriginalStopped {
        ctx: &ctx,
        calls: Mutex::new(Vec::new()),
    };
    let receipt = fence_retained_revive_for_rollback(&port, "fixture", &sandbox)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(*port.calls.lock().unwrap(), ["permit", "verify"]);
    let (source, home, generation) = receipt.stopped_evidence();
    assert_eq!(source, sandbox.retained_runtime_binding().unwrap());
    assert_eq!(
        home,
        sandbox.retained_home_recovery().unwrap().home_identity
    );
    assert_eq!(generation, 1);
    assert!(receipt.quiescence_proof(&ctx).is_some());
    let mut changed = ctx.clone();
    let QuiescenceTarget::Allocation { controller, .. } = &mut changed.quiescence_target else {
        panic!("fixture must be an allocation");
    };
    controller.as_mut().unwrap().resource_version = "5".into();
    assert!(receipt.quiescence_proof(&changed).is_none());
    changed = ctx.clone();
    changed.lease.op_fence += 1;
    assert!(receipt.quiescence_proof(&changed).is_none());

    const AT: &str = "2026-09-06T00:00:00Z";
    let mut foreign = sandbox.clone();
    foreign
        .lifecycle
        .suspended_runtime
        .as_mut()
        .unwrap()
        .runtime_version = "foreign-image".into();
    let foreign_receipt = fence_retained_revive_for_rollback(&port, "fixture", &sandbox)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        foreign_receipt.prepare_publication(&foreign, AT),
        Err(layer2_core::sandbox::SandboxStoreError::Conflict)
    ));

    let paused = receipt.prepare_publication(&sandbox, AT).unwrap();
    assert_eq!(paused.status, layer2_core::sandbox::SandboxStatus::Paused);
    assert!(paused.runtime.is_none());
    assert_eq!(paused.updated_at, AT);
    assert_eq!(
        paused.retained_runtime_binding(),
        sandbox.retained_runtime_binding()
    );
    assert_eq!(
        paused.retained_home_recovery(),
        sandbox.retained_home_recovery()
    );
}

#[test]
fn quiescence_diagnostic_chars_keep_visible_prefix() {
    use cma_sandbox_ops::worker::lifecycle::unpublished_recovery_rules::recovery_diagnostic_chars;
    assert!(recovery_diagnostic_chars("").is_empty());
    assert!(recovery_diagnostic_chars("\u{1f}\u{7f}\u{9f}").is_empty());
    assert_eq!(
        recovery_diagnostic_chars("\u{1f} é\u{7f}\u{a0}🙂\u{9f}"),
        [' ', 'é', '\u{a0}', '🙂']
    );
    let detail = format!("{}\u{7f}🙂after", "é".repeat(299));
    let mut expected = vec!['é'; 299];
    expected.push('🙂');
    assert_eq!(recovery_diagnostic_chars(&detail), expected);
}
