use agent_client_protocol_schema::v1::{
    ContentBlock, ContentChunk, SessionUpdate, TextContent, ToolCall, ToolCallUpdate,
    ToolCallUpdateFields, ToolKind,
};
use cma_sandbox_contract::{
    agent_provider::ModelConnectionServices,
    binding_diagnostics,
    conversation::reported_tool_exit_code,
    file_read_diagnostics,
    receiver_settlement::ReceiverSettlementFailure as Failure,
    runtime::RuntimeLifecycle,
    runtime_startup_policy::{
        running_image_matches, RetainedStartupPolicyExpectation as Expectation,
    },
    sandbox_metrics::{self, SourceMetric},
};
use serde_json::json;
use std::{collections::BTreeSet, fmt::Debug};

#[test]
fn receiver_settlement_labels_and_transience() {
    const DEADLINE: &str = Failure::Deadline.as_str();
    assert_eq!(DEADLINE, "deadline");
    for (failure, label, is_transient) in [
        (Failure::Deadline, "deadline", true),
        (Failure::Unavailable, "unavailable", true),
        (
            Failure::IncompatibleProtocol,
            "incompatible_protocol",
            false,
        ),
        (Failure::Invalid, "invalid", false),
        (Failure::AuthorityLost, "authority_lost", false),
        (Failure::Unclassified, "unclassified", false),
    ] {
        assert_eq!(failure.as_str(), label);
        assert_eq!(failure.is_transient(), is_transient, "{label}");
    }
}

#[test]
fn startup_policy_matches_only_the_admitted_readback() {
    for (contract, recovery, expected) in [
        ("4", false, true),
        ("4", true, false),
        ("3", false, false),
        ("04", false, false),
        (" 4", false, false),
        ("4 ", false, false),
        ("", false, false),
    ] {
        assert_eq!(Expectation::Contract4.matches(contract, recovery), expected);
    }
    for enabled in [false, true] {
        for contract in ["3", "4", "future", ""] {
            let expectation = Expectation::HistoricalJournal { enabled };
            assert!(expectation.matches(contract, enabled));
            assert!(!expectation.matches(contract, !enabled));
        }
    }
}

#[test]
fn running_image_accepts_only_the_expected_literal_identity() {
    for (observed, expected) in [
        ("manifest-fixture", true),
        ("config-fixture", true),
        ("docker-pullable://manifest-fixture", true),
        ("containerd://config-fixture", true),
        ("docker://config-fixture", true),
        ("docker-pullable://config-fixture", false),
        ("containerd://manifest-fixture", false),
        ("docker://manifest-fixture", false),
        ("docker-pullable://manifest-fixturf", false),
        ("containerd://config-fixturf", false),
        ("docker://config-fixturf", false),
        ("docker-pullable:/Xmanifest-fixture", false),
        ("containerd:/Xconfig-fixture", false),
        ("docker:/Xconfig-fixture", false),
        ("Docker-pullable://manifest-fixture", false),
        ("Containerd://config-fixture", false),
        ("Docker://config-fixture", false),
        ("Manifest-fixture", false),
        ("Config-fixture", false),
        ("docker-pullable://Manifest-fixture", false),
        ("containerd://Config-fixture", false),
        ("docker://Config-fixture", false),
        (" config-fixture", false),
        ("config-fixture ", false),
        ("manifest-fixture ", false),
        (
            "docker-pullable://docker-pullable://manifest-fixture",
            false,
        ),
        ("containerd://docker://config-fixture", false),
        ("containerd://containerd://config-fixture", false),
        ("docker://docker://config-fixture", false),
        ("docker://containerd://config-fixture", false),
        ("prefix-config-fixture", false),
        ("", false),
    ] {
        assert_eq!(
            running_image_matches(observed, "manifest-fixture", "config-fixture"),
            expected,
            "{observed}"
        );
    }
    assert!(running_image_matches(
        "docker://config-fixture",
        "docker://config-fixture",
        "other"
    ));
    assert!(running_image_matches(
        "docker-pullable://manifest-fixture",
        "other",
        "docker-pullable://manifest-fixture"
    ));
    for (observed, manifest, config, expected) in [
        (
            "containerd://config-fixture",
            "containerd://config-fixture",
            "other",
            true,
        ),
        (
            "docker-pullable://manifest-fixture",
            "docker-pullable://manifest-fixture",
            "other",
            false,
        ),
        (
            "containerd://config-fixture",
            "other",
            "containerd://config-fixture",
            false,
        ),
        (
            "docker://config-fixture",
            "other",
            "docker://config-fixture",
            false,
        ),
        (
            "docker-pullable://docker-pullable://manifest-fixture",
            "docker-pullable://manifest-fixture",
            "other",
            true,
        ),
        (
            "containerd://docker://config-fixture",
            "other",
            "docker://config-fixture",
            true,
        ),
        (
            "docker://containerd://config-fixture",
            "other",
            "containerd://config-fixture",
            true,
        ),
        (
            "containerd://containerd://config-fixture",
            "other",
            "containerd://config-fixture",
            true,
        ),
        (
            "docker://docker://config-fixture",
            "other",
            "docker://config-fixture",
            true,
        ),
        ("docker-pullable://", "", "other", true),
        ("containerd://", "other", "", true),
        ("docker://", "other", "", true),
        ("docker:/", "other", "", false),
        ("", "", "other", true),
        ("", "other", "", true),
        ("docker://café", "other", "café", true),
        ("docker://café", "other", "cafe\u{301}", false),
        ("docker://cafe\u{301}", "other", "café", false),
        ("docker://cafe\u{301}", "other", "cafe\u{301}", true),
        ("docker://cafÉ", "other", "café", false),
        ("docker-pullable://café", "café", "other", true),
        ("docker-pullable://café", "cafe\u{301}", "other", false),
        ("docker-pullable://cafe\u{301}", "café", "other", false),
        (
            "docker-pullable://cafe\u{301}",
            "cafe\u{301}",
            "other",
            true,
        ),
        ("docker-pullable://cafÉ", "café", "other", false),
        ("containerd://café", "other", "café", true),
        ("containerd://café", "other", "cafe\u{301}", false),
        ("containerd://cafe\u{301}", "other", "café", false),
        ("containerd://cafe\u{301}", "other", "cafe\u{301}", true),
        ("containerd://cafÉ", "other", "café", false),
        ("café", "café", "other", true),
        ("café", "cafe\u{301}", "other", false),
        ("cafe\u{301}", "café", "other", false),
        ("cafe\u{301}", "cafe\u{301}", "other", true),
        ("cafÉ", "café", "other", false),
        ("café", "other", "café", true),
        ("café", "other", "cafe\u{301}", false),
        ("cafe\u{301}", "other", "café", false),
        ("cafe\u{301}", "other", "cafe\u{301}", true),
        ("cafÉ", "other", "café", false),
        (
            "containerd://config-fixture\0",
            "other",
            "config-fixture",
            false,
        ),
        (
            "docker://config-fixture\0",
            "other",
            "config-fixture",
            false,
        ),
        (
            "docker-pullable://manifest-fixture\0",
            "manifest-fixture",
            "other",
            false,
        ),
    ] {
        assert_eq!(
            running_image_matches(observed, manifest, config),
            expected,
            "{:?}",
            (observed, manifest, config)
        );
    }
}

#[test]
fn running_state_ignores_ascii_case_only() {
    for (state, expected) in [
        ("running", true),
        ("RUNNING", true),
        ("rUnNiNg", true),
        (" running", false),
        ("running ", false),
        ("runnin", false),
        ("running-ish", false),
        ("runnİng", false),
        ("runnıng", false),
        ("stopped", false),
        ("runnin\0", false),
        ("", false),
    ] {
        let lifecycle = RuntimeLifecycle {
            state: state.into(),
            reason: Some("fixture-reason".into()),
        };
        assert_eq!(lifecycle.is_running(), expected, "{state}");
    }
    let decoded: RuntimeLifecycle = serde_json::from_str(r#"{"state":"rUnNiNg"}"#).unwrap();
    assert_eq!(decoded.reason, None);
    assert!(decoded.is_running());
    assert_eq!(
        serde_json::to_string(&decoded).unwrap(),
        r#"{"state":"rUnNiNg"}"#
    );
    assert!(
        serde_json::from_str::<RuntimeLifecycle>(r#"{"state":"running","extra":true}"#).is_err()
    );

    let mut expected_running = RuntimeLifecycle::default();
    for upper in 0..(1 << 7) {
        expected_running.state = "running"
            .bytes()
            .enumerate()
            .map(|(index, byte)| {
                if upper & (1 << index) != 0 {
                    byte.to_ascii_uppercase()
                } else {
                    byte
                }
            })
            .map(char::from)
            .collect();
        assert!(
            expected_running.is_running(),
            "{:?}",
            expected_running.state
        );
    }
    for index in 0.."running".len() {
        let mut wrong_state = String::from("running");
        wrong_state.replace_range(index..=index, "x");
        let lifecycle = RuntimeLifecycle {
            state: wrong_state,
            reason: Some("running".into()),
        };
        assert!(!lifecycle.is_running(), "{:?}", lifecycle.state);
    }
}

#[test]
fn connection_service_names_are_exact() {
    let services = ModelConnectionServices {
        managed: "Managed",
        legacy_managed: "old-managed",
        subscription: " subscription ",
    };
    for (service, expected) in [
        ("Managed", true),
        ("old-managed", true),
        (" subscription ", true),
        ("managed", false),
        ("Old-managed", false),
        ("subscription", false),
        ("", false),
    ] {
        assert_eq!(services.contains(service), expected, "{service:?}");
    }
}

#[test]
fn only_execute_tool_updates_report_an_integral_exit_code() {
    let call = SessionUpdate::ToolCall(
        ToolCall::new(" tool-fixture ", "independent title")
            .kind(ToolKind::Execute)
            .raw_output(json!({"exit_code": -7, "other": 21})),
    );
    let (id, code) = reported_tool_exit_code(&call).unwrap();
    assert_eq!(id.0.as_ref(), " tool-fixture ");
    assert_eq!(code, -7);
    let wrong_tool = SessionUpdate::ToolCall(
        ToolCall::new("tool-fixture", "another title")
            .kind(ToolKind::Read)
            .raw_output(json!({"exit_code": 9})),
    );
    assert_eq!(reported_tool_exit_code(&wrong_tool), None);

    for (kind, output, expected) in [
        (
            ToolKind::Execute,
            Some(json!({"exit_code": -2_147_483_648_i64})),
            Some(i32::MIN),
        ),
        (ToolKind::Execute, Some(json!({"exit_code": 0})), Some(0)),
        (
            ToolKind::Execute,
            Some(json!({"exit_code": 2_147_483_647_i64})),
            Some(i32::MAX),
        ),
        (
            ToolKind::Execute,
            Some(json!({"exit_code": -2_147_483_649_i64})),
            None,
        ),
        (
            ToolKind::Execute,
            Some(json!({"exit_code": 2_147_483_648_i64})),
            None,
        ),
        (
            ToolKind::Execute,
            Some(json!({"exit_code": i64::MIN})),
            None,
        ),
        (
            ToolKind::Execute,
            Some(json!({"exit_code": i64::MAX})),
            None,
        ),
        (
            ToolKind::Execute,
            Some(json!({"exit_code": 9_223_372_036_854_775_808_u64})),
            None,
        ),
        (
            ToolKind::Execute,
            Some(json!({"exit_code": u64::MAX})),
            None,
        ),
        (ToolKind::Execute, Some(json!({"exit_code": "0"})), None),
        (ToolKind::Execute, Some(json!({"exit_code": 0.0})), None),
        (ToolKind::Execute, Some(json!({"exit_code": 1.5})), None),
        (ToolKind::Execute, Some(json!({"exit_code": true})), None),
        (ToolKind::Execute, Some(json!({"exit_code": false})), None),
        (ToolKind::Execute, Some(json!({"exit_code": null})), None),
        (ToolKind::Execute, Some(json!({"exit_code": []})), None),
        (ToolKind::Execute, Some(json!({"exit_code": {}})), None),
        (ToolKind::Execute, Some(json!({"other": 0})), None),
        (ToolKind::Execute, Some(json!({"exitCode": 0})), None),
        (ToolKind::Execute, Some(json!({"EXIT_CODE": 0})), None),
        (ToolKind::Execute, Some(json!({"Exit_Code": 0})), None),
        (ToolKind::Execute, Some(json!({" exit_code": 0})), None),
        (ToolKind::Execute, Some(json!({"exit_code ": 0})), None),
        (ToolKind::Execute, Some(json!({"exit_codé": 0})), None),
        (
            ToolKind::Execute,
            Some(json!({"exit_code\u{301}": 0})),
            None,
        ),
        (ToolKind::Execute, Some(json!({})), None),
        (ToolKind::Execute, Some(json!([0])), None),
        (ToolKind::Execute, Some(json!(0)), None),
        (ToolKind::Execute, None, None),
        (ToolKind::Read, Some(json!({"exit_code": 0})), None),
    ] {
        let mut tool_call = ToolCall::new(" tool-é-fixture ", "call title").kind(kind);
        if let Some(output) = output {
            tool_call = tool_call.raw_output(output);
        }
        let update = SessionUpdate::ToolCall(tool_call);
        let exit = reported_tool_exit_code(&update);
        assert_eq!(exit.map(|(_, value)| value), expected);
        if let Some((id, _)) = exit {
            assert_eq!(id.0.as_ref(), " tool-é-fixture ");
        }
    }

    for (kind, output, expected) in [
        (
            None,
            Some(json!({"exit_code": -2_147_483_648_i64})),
            Some(i32::MIN),
        ),
        (None, Some(json!({"exit_code": 0})), Some(0)),
        (
            None,
            Some(json!({"exit_code": 2_147_483_647_i64})),
            Some(i32::MAX),
        ),
        (
            Some(ToolKind::Execute),
            Some(json!({"exit_code": -2_147_483_648_i64})),
            Some(i32::MIN),
        ),
        (
            Some(ToolKind::Execute),
            Some(json!({"exit_code": 0})),
            Some(0),
        ),
        (
            Some(ToolKind::Execute),
            Some(json!({"exit_code": 2_147_483_647_i64})),
            Some(i32::MAX),
        ),
        (
            Some(ToolKind::Execute),
            Some(json!({"exit_code": -2_147_483_649_i64})),
            None,
        ),
        (
            Some(ToolKind::Execute),
            Some(json!({"exit_code": 2_147_483_648_i64})),
            None,
        ),
        (
            Some(ToolKind::Execute),
            Some(json!({"exit_code": i64::MIN})),
            None,
        ),
        (
            Some(ToolKind::Execute),
            Some(json!({"exit_code": i64::MAX})),
            None,
        ),
        (
            Some(ToolKind::Execute),
            Some(json!({"exit_code": 9_223_372_036_854_775_808_u64})),
            None,
        ),
        (
            Some(ToolKind::Execute),
            Some(json!({"exit_code": u64::MAX})),
            None,
        ),
        (
            Some(ToolKind::Execute),
            Some(json!({"exit_code": "0"})),
            None,
        ),
        (
            Some(ToolKind::Execute),
            Some(json!({"exit_code": 0.0})),
            None,
        ),
        (
            Some(ToolKind::Execute),
            Some(json!({"exit_code": false})),
            None,
        ),
        (
            Some(ToolKind::Execute),
            Some(json!({"exit_code": true})),
            None,
        ),
        (
            Some(ToolKind::Execute),
            Some(json!({"exit_code": null})),
            None,
        ),
        (Some(ToolKind::Execute), Some(json!({"EXIT_CODE": 0})), None),
        (
            Some(ToolKind::Execute),
            Some(json!({"exit_code\u{301}": 0})),
            None,
        ),
        (Some(ToolKind::Execute), Some(json!(0)), None),
        (Some(ToolKind::Execute), Some(json!({})), None),
        (Some(ToolKind::Execute), None, None),
        (Some(ToolKind::Read), Some(json!({"exit_code": 0})), None),
        (Some(ToolKind::Read), Some(json!({"exit_code": 9})), None),
        (None, Some(json!({"exit_code": -2_147_483_649_i64})), None),
        (None, Some(json!({"exit_code": 2_147_483_648_i64})), None),
        (None, Some(json!({"exit_code": i64::MIN})), None),
        (None, Some(json!({"exit_code": i64::MAX})), None),
        (
            None,
            Some(json!({"exit_code": 9_223_372_036_854_775_808_u64})),
            None,
        ),
        (None, Some(json!({"exit_code": u64::MAX})), None),
        (None, Some(json!({"other": 9})), None),
        (None, Some(json!({"exitCode": 9})), None),
        (None, Some(json!({"EXIT_CODE": 9})), None),
        (None, Some(json!({"Exit_Code": 9})), None),
        (None, Some(json!({" exit_code": 9})), None),
        (None, Some(json!({"exit_code ": 9})), None),
        (None, Some(json!({"exit_codé": 9})), None),
        (None, Some(json!({"exit_code\u{301}": 9})), None),
        (None, Some(json!({})), None),
        (None, Some(json!({"exit_code": "9"})), None),
        (None, Some(json!({"exit_code": 9.0})), None),
        (None, Some(json!({"exit_code": 1.5})), None),
        (None, Some(json!({"exit_code": true})), None),
        (None, Some(json!({"exit_code": false})), None),
        (None, Some(json!({"exit_code": null})), None),
        (None, Some(json!({"exit_code": []})), None),
        (None, Some(json!({"exit_code": {}})), None),
        (None, Some(json!([9])), None),
        (None, Some(json!(9)), None),
        (None, None, None),
    ] {
        let update_id = " update-MiXé ";
        let fields = ToolCallUpdateFields::new().kind(kind).raw_output(output);
        let update = SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(update_id, fields));
        let exit = reported_tool_exit_code(&update);
        assert_eq!(exit.map(|(_, value)| value), expected);
        if let Some((id, _)) = exit {
            assert_eq!(id.0.as_ref(), update_id);
        }
    }

    let text = SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(
        TextContent::new("exit_code: 9"),
    )));
    assert_eq!(reported_tool_exit_code(&text), None);
}

#[test]
fn metric_selectors_and_labels_keep_their_literal_contract() {
    assert_eq!(
        sandbox_metrics::REPORT_SOURCE,
        "victoriametrics:kubelet-resource-and-volume:v1"
    );
    assert_eq!(sandbox_metrics::SOURCE_JOB, "kubelet");
    assert_eq!(sandbox_metrics::VOLUME_IDENTITY_KIND, "pvc");
    assert_eq!(sandbox_metrics::VOLUME_UID_LABEL, "pvc_uid");
    for (metric, name, stream, identity, path, is_volume) in [
        (
            SourceMetric::CpuCounter,
            "container_cpu_usage_seconds_total",
            "cma.sandbox.cpu.runtime_core_seconds",
            "pod",
            "/metrics/resource",
            false,
        ),
        (
            SourceMetric::WorkingSet,
            "container_memory_working_set_bytes",
            "cma.sandbox.ram.working_set_gib_seconds",
            "pod",
            "/metrics/resource",
            false,
        ),
        (
            SourceMetric::VolumeUsed,
            "kubelet_volume_stats_used_bytes",
            "cma.sandbox.disk.pvc_used_gib_seconds",
            "persistentvolumeclaim",
            "/metrics",
            true,
        ),
        (
            SourceMetric::VolumeCapacity,
            "kubelet_volume_stats_capacity_bytes",
            "cma.sandbox.disk.pvc_capacity_gib_seconds",
            "persistentvolumeclaim",
            "/metrics",
            true,
        ),
    ] {
        assert_eq!(metric.name(), name);
        assert_eq!(metric.usage_stream_code(), stream);
        assert_eq!(metric.identity_label(), identity);
        assert_eq!(metric.metrics_path(), path);
        assert_eq!(metric.is_volume(), is_volume);
    }
    for (label, expected) in [
        ("a".to_owned(), true),
        ("z0-._9".to_owned(), true),
        ("a".repeat(253), true),
        ("a".repeat(254), false),
        (String::new(), false),
        ("A".to_owned(), false),
        ("a ".to_owned(), false),
        ("a/b".to_owned(), false),
        ("aá".to_owned(), false),
        ("a\n".to_owned(), false),
    ] {
        assert_eq!(sandbox_metrics::label(&label), expected, "{label:?}");
    }
}

fn clone_via<T: Clone>(value: &T) -> T {
    value.clone()
}

fn require_copy_debug<T: Copy + Clone + Debug + Send + Sync + 'static>() {}

fn require_copy_eq_debug<T: Copy + Clone + Debug + PartialEq + Eq + Send + Sync + 'static>() {}

#[test]
fn binding_diagnostic_stage_names_are_exact() {
    use binding_diagnostics::Stage;

    require_copy_debug::<Stage>();
    let cases = [
        (Stage::DurableRead, "durable_read", "DurableRead"),
        (Stage::Adoption, "adoption", "Adoption"),
        (Stage::NativeIdentity, "native_identity", "NativeIdentity"),
        (
            Stage::NativeReadiness,
            "native_readiness",
            "NativeReadiness",
        ),
        (
            Stage::NativeAssignment,
            "native_assignment",
            "NativeAssignment",
        ),
        (Stage::TransportWait, "transport_wait", "TransportWait"),
        (Stage::Status, "status", "Status"),
        (
            Stage::FinalLossObservation,
            "final_loss_observation",
            "FinalLossObservation",
        ),
        (
            Stage::InterruptionObservation,
            "interruption_observation",
            "InterruptionObservation",
        ),
        (Stage::Transaction, "transaction", "Transaction"),
    ];
    let mut seen = BTreeSet::new();
    for (index, (stage, expected_name, expected_debug)) in cases.into_iter().enumerate() {
        let matched = match stage {
            Stage::DurableRead => 0,
            Stage::Adoption => 1,
            Stage::NativeIdentity => 2,
            Stage::NativeReadiness => 3,
            Stage::NativeAssignment => 4,
            Stage::TransportWait => 5,
            Stage::Status => 6,
            Stage::FinalLossObservation => 7,
            Stage::InterruptionObservation => 8,
            Stage::Transaction => 9,
        };
        assert_eq!(matched, index);
        assert_eq!(stage as usize, index);
        assert_eq!(stage.name(), expected_name);
        assert_eq!(format!("{stage:?}"), expected_debug);
        let cloned = clone_via(&stage);
        assert_eq!(cloned.name(), expected_name);
        assert_eq!(format!("{cloned:?}"), expected_debug);
        assert!(seen.insert(expected_name));
    }
    assert_eq!(seen.len(), 10);
}

#[test]
fn binding_diagnostic_outcome_names_are_exact() {
    use binding_diagnostics::Outcome;

    require_copy_debug::<Outcome>();
    let cases = [
        (Outcome::Complete, "complete", "Complete"),
        (Outcome::Absent, "absent", "Absent"),
        (Outcome::Refused, "refused", "Refused"),
        (Outcome::Unavailable, "unavailable", "Unavailable"),
        (Outcome::Capacity, "capacity", "Capacity"),
        (Outcome::Conflict, "conflict", "Conflict"),
        (Outcome::Corrupt, "corrupt", "Corrupt"),
        (Outcome::Superseded, "superseded", "Superseded"),
        (Outcome::NotEligible, "not_eligible", "NotEligible"),
        (
            Outcome::RecoveryScheduled,
            "recovery_scheduled",
            "RecoveryScheduled",
        ),
        (Outcome::Failed, "failed", "Failed"),
        (Outcome::Deadline, "deadline", "Deadline"),
        (Outcome::Cancelled, "cancelled", "Cancelled"),
    ];
    let mut seen = BTreeSet::new();
    for (index, (outcome, expected_name, expected_debug)) in cases.into_iter().enumerate() {
        let matched = match outcome {
            Outcome::Complete => 0,
            Outcome::Absent => 1,
            Outcome::Refused => 2,
            Outcome::Unavailable => 3,
            Outcome::Capacity => 4,
            Outcome::Conflict => 5,
            Outcome::Corrupt => 6,
            Outcome::Superseded => 7,
            Outcome::NotEligible => 8,
            Outcome::RecoveryScheduled => 9,
            Outcome::Failed => 10,
            Outcome::Deadline => 11,
            Outcome::Cancelled => 12,
        };
        assert_eq!(matched, index);
        assert_eq!(outcome as usize, index);
        assert_eq!(outcome.name(), expected_name);
        assert_eq!(format!("{outcome:?}"), expected_debug);
        let cloned = clone_via(&outcome);
        assert_eq!(cloned.name(), expected_name);
        assert_eq!(format!("{cloned:?}"), expected_debug);
        assert!(seen.insert(expected_name));
    }
    assert_eq!(seen.len(), 13);
}

#[test]
fn file_read_diagnostic_stage_labels_are_exact() {
    use file_read_diagnostics::Stage;

    require_copy_eq_debug::<Stage>();
    let cases = [
        (Stage::Authorization, "auth", "Authorization"),
        (Stage::RuntimeStatus, "runtime_status", "RuntimeStatus"),
        (
            Stage::HomeBeforeStatus,
            "home_before_status",
            "HomeBeforeStatus",
        ),
        (
            Stage::HomeAfterStatus,
            "home_after_status",
            "HomeAfterStatus",
        ),
        (Stage::RuntimeRead, "runtime_read", "RuntimeRead"),
        (Stage::ReadBinding, "read_binding", "ReadBinding"),
        (
            Stage::ReadBindingReused,
            "read_binding_reused",
            "ReadBindingReused",
        ),
        (Stage::ReadPolicy, "read_policy", "ReadPolicy"),
        (
            Stage::ReceiptValidation,
            "receipt_validation",
            "ReceiptValidation",
        ),
        (Stage::StatusEndpoint, "status_endpoint", "StatusEndpoint"),
        (Stage::ReadEndpoint, "read_endpoint", "ReadEndpoint"),
        (Stage::StatusControl, "status_control", "StatusControl"),
        (Stage::ReadControl, "read_control", "ReadControl"),
        (
            Stage::StatusPostValidation,
            "status_post_validation",
            "StatusPostValidation",
        ),
        (Stage::FinalFence, "final_fence", "FinalFence"),
    ];
    let mut seen = BTreeSet::new();
    for (index, (stage, expected_label, expected_debug)) in cases.iter().enumerate() {
        let matched = match stage {
            Stage::Authorization => 0,
            Stage::RuntimeStatus => 1,
            Stage::HomeBeforeStatus => 2,
            Stage::HomeAfterStatus => 3,
            Stage::RuntimeRead => 4,
            Stage::ReadBinding => 5,
            Stage::ReadBindingReused => 6,
            Stage::ReadPolicy => 7,
            Stage::ReceiptValidation => 8,
            Stage::StatusEndpoint => 9,
            Stage::ReadEndpoint => 10,
            Stage::StatusControl => 11,
            Stage::ReadControl => 12,
            Stage::StatusPostValidation => 13,
            Stage::FinalFence => 14,
        };
        assert_eq!(matched, index);
        assert_eq!(*stage as usize, index);
        assert_eq!(stage.label(), *expected_label);
        assert_eq!(format!("{stage:?}"), *expected_debug);
        assert_eq!(clone_via(stage), *stage);
        assert!(seen.insert(*expected_label));
        for (other_index, (other, _, _)) in cases.iter().enumerate() {
            assert_eq!(stage == other, index == other_index);
        }
    }
    assert_eq!(seen.len(), 15);
}

#[test]
fn file_read_diagnostic_outcome_labels_are_exact() {
    use file_read_diagnostics::Outcome;

    require_copy_eq_debug::<Outcome>();
    let cases = [
        (Outcome::Completed, "completed", "Completed"),
        (Outcome::Error, "error", "Error"),
        (Outcome::Cancelled, "cancelled", "Cancelled"),
    ];
    let mut seen = BTreeSet::new();
    for (index, (outcome, expected_label, expected_debug)) in cases.iter().enumerate() {
        let matched = match outcome {
            Outcome::Completed => 0,
            Outcome::Error => 1,
            Outcome::Cancelled => 2,
        };
        assert_eq!(matched, index);
        assert_eq!(*outcome as usize, index);
        assert_eq!(outcome.label(), *expected_label);
        assert_eq!(format!("{outcome:?}"), *expected_debug);
        assert_eq!(clone_via(outcome), *outcome);
        assert!(seen.insert(*expected_label));
        for (other_index, (other, _, _)) in cases.iter().enumerate() {
            assert_eq!(outcome == other, index == other_index);
        }
    }
    assert_eq!(seen.len(), 3);
}

#[test]
fn create_dispatch_requires_both_original_identity_fields() {
    use cma_sandbox_contract::create_allocation::create_dispatch_matches;
    assert!(create_dispatch_matches(
        "sandbox-fixture",
        9,
        "sandbox-fixture",
        9
    ));
    assert!(!create_dispatch_matches(
        "sandbox-fixture",
        9,
        "Sandbox-fixture",
        9
    ));
    assert!(!create_dispatch_matches(
        "sandbox-fixture",
        9,
        "sandbox-fixture",
        10
    ));
    assert!(!create_dispatch_matches(
        "sandbox-fixture",
        9,
        "other-fixture",
        10
    ));
}
