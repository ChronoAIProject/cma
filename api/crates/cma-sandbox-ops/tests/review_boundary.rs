use std::sync::Mutex;

use cma_sandbox_ops::review_rules::*;
use cma_sandbox_ops::runtime_attachment::observe_runtime_or_inventory;
use layer3_adapter::{
    AdapterCapabilities, AdapterError, AgentOpenRequest, ConversationChannel, ConversationUpdate,
    ResourceReading, RuntimeHandle, RuntimeLifecycle, RuntimeObservation, RuntimeRecovery,
    RuntimeRecoveryInspection, RuntimeRecoveryInspectionError, RuntimeRecoveryInspectionRequest,
    RuntimeRecoveryQuiescence, RuntimeRecoveryQuiescenceRequest, SandboxAdapter, SandboxSpec,
    RUNTIME_CONTRACT_VERSION,
};

#[derive(Clone, Copy)]
enum Reply {
    NoPort,
    Unsupported,
    Unavailable,
    Exact,
    Foreign,
    Absent,
}

struct RecordingAdapter {
    reply: Reply,
    calls: Mutex<Vec<&'static str>>,
}

#[async_trait::async_trait]
impl RuntimeRecovery<layer3_adapter::ConcreteSandboxAdapterTypes> for RecordingAdapter {
    async fn observe_runtime(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.calls.lock().unwrap().push("observe");
        let observed = RuntimeObservation {
            sandbox_id: "sandbox".into(),
            generation: 7,
            handle: if matches!(self.reply, Reply::Foreign) {
                RuntimeHandle::new("agent-sandbox:foreign")
            } else {
                handle.clone()
            },
            image_sha256: "image".into(),
            spec_fingerprint: "spec".into(),
            runtime_contract: RUNTIME_CONTRACT_VERSION.into(),
            lifecycle: RuntimeLifecycle {
                state: "Running".into(),
                reason: None,
            },
        };
        match self.reply {
            Reply::Exact | Reply::Foreign => Ok(Some(observed)),
            Reply::Absent => Ok(None),
            Reply::Unsupported => Err(AdapterError::Unsupported("GET unavailable".into())),
            Reply::Unavailable => Err(AdapterError::Unavailable("GET failed".into())),
            Reply::NoPort => panic!("missing port cannot be called"),
        }
    }

    async fn inspect_recovery(
        &self,
        _: &RuntimeRecoveryInspectionRequest,
    ) -> Result<RuntimeRecoveryInspection, RuntimeRecoveryInspectionError> {
        panic!("read-only observation cannot inspect recovery")
    }

    async fn quiesce_recovery(
        &self,
        _: &RuntimeRecoveryQuiescenceRequest,
    ) -> layer3_adapter::Result<RuntimeRecoveryQuiescence> {
        panic!("read-only observation cannot quiesce recovery")
    }
}

#[async_trait::async_trait]
impl SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes> for RecordingAdapter {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    fn runtime_recovery(&self) -> Option<&dyn RuntimeRecovery<layer3_adapter::ConcreteSandboxAdapterTypes>> {
        self.calls.lock().unwrap().push("port");
        (!matches!(self.reply, Reply::NoPort)).then_some(self as &dyn RuntimeRecovery<layer3_adapter::ConcreteSandboxAdapterTypes>)
    }

    async fn runtime_inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
        self.calls.lock().unwrap().push("list");
        Ok(Vec::new())
    }

    async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("read-only observation cannot provision")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        retained_settings: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        panic!("read-only observation cannot reconnect: {retained_settings:?}")
    }

    async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
        panic!("read-only observation cannot read usage")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("read-only observation cannot teardown")
    }
}

#[tokio::test]
async fn exact_observation_never_falls_back_to_fleet_listing() {
    let handle = RuntimeHandle::new("agent-sandbox:fixture");
    for (reply, no_list, expected, calls) in [
        (Reply::Exact, true, "one", &["port", "observe"][..]),
        (Reply::Absent, true, "empty", &["port", "observe"][..]),
        (Reply::Foreign, true, "rejected", &["port", "observe"][..]),
        (Reply::Foreign, false, "rejected", &["port", "observe"][..]),
        (
            Reply::Unavailable,
            false,
            "unavailable",
            &["port", "observe"][..],
        ),
        (
            Reply::Unsupported,
            true,
            "unsupported",
            &["port", "observe"][..],
        ),
        (
            Reply::Unsupported,
            false,
            "empty",
            &["port", "observe", "list"][..],
        ),
        (Reply::NoPort, true, "unavailable", &["port"][..]),
        (Reply::NoPort, false, "empty", &["port", "list"][..]),
    ] {
        let adapter = RecordingAdapter {
            reply,
            calls: Mutex::new(Vec::new()),
        };
        let result = observe_runtime_or_inventory(&adapter, &handle, no_list).await;
        let tag = match result {
            Ok(items) if items.is_empty() => "empty",
            Ok(items) => {
                assert_eq!(items.len(), 1);
                assert_eq!(items[0].handle, handle);
                "one"
            }
            Err(AdapterError::Rejected(_)) => "rejected",
            Err(AdapterError::Unavailable(_)) => "unavailable",
            Err(AdapterError::Unsupported(_)) => "unsupported",
            Err(other) => panic!("unexpected refusal: {other}"),
        };
        assert_eq!(tag, expected);
        assert_eq!(adapter.calls.lock().unwrap().as_slice(), calls);
    }
}

#[test]
fn reviewed_authority_rules_distinguish_error_and_retained_cases() {
    assert_eq!(
        bound_inspection(true, true, true, Some(Ok(false))),
        BoundInspection::Replaced
    );
    assert_eq!(
        bound_inspection(false, true, false, Some(Ok(true))),
        BoundInspection::RuntimeRefused
    );
    assert_eq!(
        bound_inspection(true, true, true, None),
        BoundInspection::MissingStatus
    );
    assert_eq!(
        retained_check(true, true, Some((false, true))),
        RecoveryCheck::AuthorityChanged
    );
    assert_eq!(
        retained_check(true, false, Some((true, true))),
        RecoveryCheck::UnsupportedImage
    );
    assert_eq!(
        retained_check(true, true, Some((true, false))),
        RecoveryCheck::EvidenceUnavailable
    );
    assert_eq!(
        startup_admission(HoldState::Resuming { ready: false }),
        StartupAdmission::Hold
    );
    assert_eq!(
        startup_admission(HoldState::Resuming { ready: true }),
        StartupAdmission::Proceed
    );
    assert!(keep_hold_entry(true, false, false, true));
    assert!(!keep_hold_entry(true, true, true, false));
    assert_eq!(reserved_generation(Some(7), true, 8), Some(7));
    assert!(!reserved_drift(true, false));
    assert_eq!(unpublished_generation(1, Some(2), false), None);
    assert_eq!(hydration_decision(true, true, None), Hydration::MissingBoot);
    assert!(!reopening_retry(RecoveryDisposition::AuthorityChanged));
    assert!(reopening_retry(RecoveryDisposition::EvidenceUnavailable));
}

#[test]
fn reviewed_provider_and_model_rules_keep_exact_caps_and_refusals() {
    assert!(permanent_quota_code("billing_not_active"));
    assert!(!permanent_quota_code("rate_limit_exceeded"));
    assert!(ascii_case_equal(b"APPLICATION/JSON", b"application/json"));
    assert!(!ascii_case_equal(b"json", b"jsox"));
    assert_eq!(endpoint_scheme(b"/relative", false), EndpointScheme::Refuse);
    assert!(!title_response_headers(1, true, true, false));
    assert!(title_response_headers(1, true, false, false));
    assert!(!title_response_headers(1, true, false, true));
    assert!(!suggestion_headers(
        true,
        Some("application/json"),
        false,
        true
    ));
    assert!(model_body(16384, 16384, false));
    assert!(!model_body(16384, 16384, true));
    assert!(!suggestion_shape(
        false,
        2,
        Some("assistant"),
        1,
        Some("output_text"),
        Some(4096)
    ));
    assert!(suggestion_shape(
        false,
        1,
        Some("assistant"),
        1,
        Some("output_text"),
        Some(4096)
    ));
    assert_eq!(
        suggestion_usage(Some(128), false, Some(32), true),
        (true, false)
    );
    assert_eq!(
        suggestion_usage(Some(129), true, Some(32), true),
        (false, true)
    );
}
