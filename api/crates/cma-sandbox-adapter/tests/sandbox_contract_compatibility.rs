use cma_sandbox_adapter::RuntimeHandle;

#[test]
fn recovery_requests_and_startup_readback_keep_the_adapter_identity_type() {
    use cma_sandbox_adapter::{
        AdapterError, RetainedStartupPolicyExpectation, RetainedStartupPolicyReadback,
        RuntimeRecoveryInspectionRequest, RuntimeRecoveryQuiescenceRequest, RuntimeStatusRequest,
    };
    use cma_sandbox_contract::{runtime_recovery, runtime_startup_policy};

    let request: RuntimeStatusRequest = serde_json::from_str(
        r#"{"sandbox_id":"sandbox-fixture","generation":7,"home_identity":"abcdefghijklmnopqrstuvwxyz0123456789_-ABCDE"}"#,
    )
    .unwrap();
    let validate = |request: &RuntimeStatusRequest| -> cma_sandbox_adapter::Result<()> {
        request.validate().map_err(Into::into)
    };
    assert_eq!(validate(&request), Ok(()));

    let readback = RetainedStartupPolicyReadback {
        runtime: &request,
        boot_id: "boot-fixture",
        image: "image-fixture",
        config_digest: "config-fixture",
        expectation: RetainedStartupPolicyExpectation::Contract4,
    };
    let readback: runtime_startup_policy::RetainedStartupPolicyReadback<'_, RuntimeStatusRequest> =
        readback;
    assert!(std::ptr::eq(readback.runtime, &request));
    assert!(readback.expectation.matches("4", false));

    let inspection = RuntimeRecoveryInspectionRequest {
        runtime: RuntimeHandle::new("runtime-fixture"),
        identity: request.clone(),
        boot_id: "boot-fixture".into(),
        conversations: Vec::new(),
    };
    let inspection: runtime_recovery::RuntimeRecoveryInspectionRequest<
        RuntimeHandle,
        RuntimeStatusRequest,
    > = inspection;
    let quiescence = RuntimeRecoveryQuiescenceRequest {
        source: inspection,
        operation_id: "operation-fixture".into(),
        provider_plan: serde_json::json!({"fixture": "evidence"}),
        provider_plan_sha256: "plan-fixture".into(),
    };
    let quiescence: runtime_recovery::RuntimeRecoveryQuiescenceRequest<
        RuntimeHandle,
        RuntimeStatusRequest,
    > = quiescence;
    assert_eq!(quiescence.source.identity, request);
    assert_eq!(quiescence.source.runtime.as_str(), "runtime-fixture");
    let invalid = RuntimeStatusRequest {
        generation: 0,
        ..request
    };
    assert_eq!(
        validate(&invalid),
        Err(AdapterError::Rejected(
            "runtime status identity is invalid".into()
        ))
    );
}

#[test]
fn metrics_errors_keep_the_adapter_variants_and_messages() {
    use cma_sandbox_adapter::{
        sandbox_metrics::{decode_export, decode_raw_export, selector, Selection, SourceMetric},
        AdapterError,
    };

    let mut selection = Selection {
        cluster: "fixture-cluster".into(),
        namespace: "fixture-namespace".into(),
        names: vec!["fixture-pod".into()],
        metric: SourceMetric::WorkingSet,
        from: 1,
        to: 60,
    };
    let refusal = AdapterError::Rejected("invalid bounded monitoring selection".into());
    let unavailable =
        AdapterError::Unavailable("monitoring response is incomplete, ambiguous or invalid".into());

    assert_eq!(selection.validate(), Ok(()));
    assert_eq!(
        decode_export(b"invalid export", &selection),
        Err(unavailable.clone())
    );
    assert_eq!(
        decode_raw_export(b"invalid export", &selection),
        Err(unavailable)
    );

    selection.names.clear();
    assert_eq!(selection.validate(), Err(refusal.clone()));
    assert_eq!(selector(&selection), Err(refusal.clone()));
    assert_eq!(
        decode_export(b"invalid export", &selection),
        Err(refusal.clone())
    );
    assert_eq!(
        decode_raw_export(b"invalid export", &selection),
        Err(refusal)
    );
}

#[tokio::test(start_paused = true)]
async fn binding_diagnostics_reexport_and_runtime_emission_keep_existing_contract() {
    use cma_sandbox_adapter::{
        binding_diagnostics::{adapter_outcome, measure, scope, Outcome, Stage},
        AdapterError, RuntimeStartupFailure, RuntimeStartupFailureClass,
    };
    use cma_sandbox_contract::binding_diagnostics as contract;
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };
    use tokio::time::{Duration, Instant};
    use tracing::{
        field::{Field, Visit},
        span::{Attributes, Id, Record},
        Event, Level, Metadata, Subscriber,
    };

    fn same<T>(_: T, _: T) {}

    same(Stage::DurableRead, contract::Stage::DurableRead);
    same(Outcome::Complete, contract::Outcome::Complete);
    same(Stage::name, contract::Stage::name);
    same(Outcome::name, contract::Outcome::name);

    let startup_hold = AdapterError::RuntimeStartupHold(RuntimeStartupFailure::new(
        RuntimeStartupFailureClass::OutOfMemory,
        3,
    ));
    for (result, expected_name, expected_debug) in [
        (Ok(()), "complete", "Complete"),
        (Err(startup_hold), "unavailable", "Unavailable"),
        (
            Err(AdapterError::Unavailable("fixture".into())),
            "unavailable",
            "Unavailable",
        ),
        (
            Err(AdapterError::InputAuthorityUnavailable("fixture".into())),
            "unavailable",
            "Unavailable",
        ),
        (
            Err(AdapterError::AtCapacity("fixture".into())),
            "capacity",
            "Capacity",
        ),
        (
            Err(AdapterError::TransactionCleanupCapacityExhausted),
            "capacity",
            "Capacity",
        ),
        (
            Err(AdapterError::OperationIdentityConflict("fixture".into())),
            "conflict",
            "Conflict",
        ),
        (
            Err(AdapterError::Rejected("fixture".into())),
            "refused",
            "Refused",
        ),
        (Err(AdapterError::AccessRevoked), "refused", "Refused"),
    ] {
        let outcome = adapter_outcome(&result);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let _guard = tracing::subscriber::set_default(Capture(seen.clone()));
        scope(
            Instant::now() + Duration::from_secs(10),
            measure(Stage::Status, async {}, |_| outcome),
        )
        .await;
        let events = seen.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].fields["outcome"], expected_name);
        assert_eq!(format!("{outcome:?}"), expected_debug);
    }

    #[derive(Debug, PartialEq, Eq)]
    struct CapturedEvent {
        level: Level,
        target: String,
        root: bool,
        elapsed_ms: Option<u64>,
        fields: BTreeMap<String, String>,
    }

    struct Capture(Arc<Mutex<Vec<CapturedEvent>>>);

    impl Subscriber for Capture {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }

        fn event(&self, event: &Event<'_>) {
            #[derive(Default)]
            struct Fields {
                elapsed_ms: Option<u64>,
                text: BTreeMap<String, String>,
            }
            impl Visit for Fields {
                fn record_u64(&mut self, field: &Field, value: u64) {
                    assert_eq!(field.name(), "elapsed_ms");
                    assert!(self.elapsed_ms.replace(value).is_none());
                }

                fn record_str(&mut self, field: &Field, value: &str) {
                    self.text.insert(field.name().into(), value.into());
                }

                fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                    assert_eq!(field.name(), "message");
                    self.text.insert(field.name().into(), format!("{value:?}"));
                }
            }
            let mut fields = Fields::default();
            event.record(&mut fields);
            self.0.lock().unwrap().push(CapturedEvent {
                level: *event.metadata().level(),
                target: event.metadata().target().into(),
                root: event.is_root(),
                elapsed_ms: fields.elapsed_ms,
                fields: fields.text,
            });
        }

        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
    }

    let captured = Arc::new(Mutex::new(Vec::new()));
    let _guard = tracing::subscriber::set_default(Capture(captured.clone()));

    let value = scope(
        Instant::now() + Duration::from_secs(20),
        measure(
            Stage::NativeAssignment,
            async {
                tokio::time::sleep(Duration::from_millis(45)).await;
                Ok::<_, AdapterError>(19)
            },
            adapter_outcome,
        ),
    )
    .await;
    assert_eq!(value, Ok(19));

    let cancelled = tokio::time::timeout(
        Duration::from_secs(5),
        scope(
            Instant::now() + Duration::from_secs(20),
            measure(Stage::TransportWait, std::future::pending::<()>(), |_| {
                Outcome::Complete
            }),
        ),
    )
    .await;
    assert!(cancelled.is_err());

    let timed_out = tokio::time::timeout(
        Duration::from_secs(20),
        scope(
            Instant::now() + Duration::from_secs(20),
            measure(Stage::DurableRead, std::future::pending::<()>(), |_| {
                Outcome::Complete
            }),
        ),
    )
    .await;
    assert!(timed_out.is_err());

    assert_eq!(
        measure(Stage::Status, async { 7 }, |_| {
            panic!("an unscoped measurement must not classify its result")
        })
        .await,
        7
    );

    let events = captured.lock().unwrap();
    let expected: Vec<CapturedEvent> = [
        ("native_assignment", "complete", 45),
        ("transport_wait", "cancelled", 5_000),
        ("durable_read", "deadline", 20_000),
    ]
    .into_iter()
    .map(|(stage, outcome, elapsed_ms)| CapturedEvent {
        level: Level::INFO,
        target: "layer3_adapter::binding_diagnostics".into(),
        root: true,
        elapsed_ms: Some(elapsed_ms),
        fields: BTreeMap::from([
            ("message".into(), "sandbox binding stage completed".into()),
            ("outcome".into(), outcome.into()),
            ("stage".into(), stage.into()),
        ]),
    })
    .collect();
    assert_eq!(*events, expected);
}

#[tokio::test(start_paused = true)]
async fn file_read_diagnostics_reexport_and_transport_keep_existing_contract() {
    use cma_sandbox_adapter::{
        file_read_diagnostics::{measure, scope, transport, Outcome, Stage, TransportPhase},
        wire::WireOperation,
    };
    use cma_sandbox_contract::file_read_diagnostics as contract;
    use std::sync::{Arc, Mutex};
    use tokio::time::Duration;

    fn same<T>(_: T, _: T) {}

    same(Stage::Authorization, contract::Stage::Authorization);
    same(Outcome::Completed, contract::Outcome::Completed);
    same(TransportPhase::Endpoint, contract::TransportPhase::Endpoint);
    same(Stage::label, contract::Stage::label);
    same(Outcome::label, contract::Outcome::label);

    let recorded = Arc::new(Mutex::new(Vec::new()));
    let observer = recorded.clone();
    scope(
        move |stage, outcome, _| {
            observer
                .lock()
                .unwrap()
                .push((stage, outcome, stage.label(), outcome.label()));
        },
        async {
            for operation in [
                WireOperation::RuntimeStatus,
                WireOperation::ReadAgentFile,
                WireOperation::WriteAgentFile,
                WireOperation::ListAgentFiles,
            ] {
                for phase in [TransportPhase::Endpoint, TransportPhase::Control] {
                    assert_eq!(
                        transport(operation, phase, async { Ok::<_, &str>(11) }).await,
                        Ok(11)
                    );
                }
            }
            for (operation, error) in [
                (WireOperation::ReadAgentFile, "fixture read error"),
                (WireOperation::ListAgentFiles, "fixture list error"),
            ] {
                assert_eq!(
                    transport(operation, TransportPhase::Control, async {
                        Err::<(), _>(error)
                    })
                    .await,
                    Err(error)
                );
            }
            assert_eq!(
                measure(Stage::ReceiptValidation, async {
                    Err::<(), _>("fixture-error")
                })
                .await,
                Err("fixture-error")
            );
            let cancelled = tokio::time::timeout(
                Duration::from_millis(5),
                measure(Stage::FinalFence, std::future::pending::<Result<(), ()>>()),
            )
            .await;
            assert!(cancelled.is_err());
        },
    )
    .await;

    assert_eq!(
        measure(Stage::Authorization, async { Ok::<_, ()>(3) }).await,
        Ok(3)
    );
    assert_eq!(
        transport(
            WireOperation::ReadAgentFile,
            TransportPhase::Control,
            async { Ok::<_, ()>(4) },
        )
        .await,
        Ok(4)
    );

    assert_eq!(
        *recorded.lock().unwrap(),
        vec![
            (
                Stage::StatusEndpoint,
                Outcome::Completed,
                "status_endpoint",
                "completed",
            ),
            (
                Stage::StatusControl,
                Outcome::Completed,
                "status_control",
                "completed",
            ),
            (
                Stage::ReadEndpoint,
                Outcome::Completed,
                "read_endpoint",
                "completed",
            ),
            (
                Stage::ReadControl,
                Outcome::Completed,
                "read_control",
                "completed",
            ),
            (Stage::ReadControl, Outcome::Error, "read_control", "error",),
            (
                Stage::ReceiptValidation,
                Outcome::Error,
                "receipt_validation",
                "error",
            ),
            (
                Stage::FinalFence,
                Outcome::Cancelled,
                "final_fence",
                "cancelled",
            ),
        ]
    );
}
