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
