use agent_client_protocol_schema::v1::{
    ContentBlock, ContentChunk, SessionUpdate, TextContent, ToolCall, ToolCallUpdate,
    ToolCallUpdateFields, ToolKind,
};
use cma_sandbox_contract::{
    agent_provider::ModelConnectionServices,
    binding_diagnostics,
    conversation::reported_tool_exit_code,
    file_read_diagnostics,
    home_inventory::{
        classify_home_inventory_row, HomeInventoryRoute, HomeInventoryRowDisposition,
    },
    home_routing::{
        check_home_attachment_sandbox, check_home_finality_acknowledgement,
        check_home_provider_scopes, check_original_home_scope, classify_home_reservation,
        home_acknowledgement_matches, home_receipt_authority, home_receipt_matches_allocation,
        native_home_receipt_matches, scoped_home_is_native, shared_legacy_home_scope,
        HomeReservation,
    },
    receiver_settlement::ReceiverSettlementFailure as Failure,
    runtime::RuntimeLifecycle,
    runtime_startup_policy::{
        running_image_matches, RetainedStartupPolicyExpectation as Expectation,
    },
    sandbox_metrics::{self, SourceMetric},
};
use serde_json::json;
use std::{cell::RefCell, collections::BTreeSet, fmt::Debug};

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

#[test]
fn home_receipt_authority_preserves_the_original_mode() {
    assert_eq!(
        home_receipt_authority(true, Some("original")),
        Ok(Some("original"))
    );
    assert_eq!(
        home_receipt_authority::<&str>(true, None),
        Err("native home authority is missing")
    );
    assert_eq!(
        home_receipt_authority(false, Some("original")),
        Err("legacy home cannot change controller ownership mode")
    );
    assert_eq!(home_receipt_authority::<&str>(false, None), Ok(None));
}

#[test]
fn native_home_receipt_reads_reference_only_after_request_and_uid() {
    for (same_request, receipt_uid) in [(false, "original"), (true, "wrong")] {
        assert_eq!(
            native_home_receipt_matches::<&str, _, _>(
                "original",
                receipt_uid,
                || same_request,
                || panic!("cannot read the storage reference yet")
            ),
            Ok(false),
        );
    }
    assert_eq!(
        native_home_receipt_matches(
            "original",
            "original",
            || true,
            || Err("original provider error")
        ),
        Err("original provider error"),
    );
    for same_reference in [false, true] {
        assert_eq!(
            native_home_receipt_matches::<&str, _, _>(
                "original",
                "original",
                || true,
                || Ok(same_reference)
            ),
            Ok(same_reference),
        );
    }
}

#[test]
fn home_receipt_checks_volume_then_digest_then_physical_identity() {
    for (recorded, digest, reference, generation, expected, calls_expected) in [
        ("other", true, "ref", "generation", false, 0),
        ("exact", false, "ref", "generation", false, 1),
        ("exact", true, "", "generation", false, 1),
        ("exact", true, "ref", "", false, 1),
        ("exact", true, "ref", "generation", true, 1),
    ] {
        let mut digest_calls = 0;
        let actual = home_receipt_matches_allocation(
            recorded,
            "exact",
            || {
                digest_calls += 1;
                digest
            },
            reference,
            generation,
        );
        assert_eq!(actual, expected);
        assert_eq!(digest_calls, calls_expected);
    }
}

#[test]
fn home_attachment_requires_the_exact_sandbox_id() {
    assert_eq!(
        check_home_attachment_sandbox("sandbox-a", "sandbox-a"),
        Ok(())
    );
    assert_eq!(
        check_home_attachment_sandbox("sandbox-a", "Sandbox-a"),
        Err("home storage belongs to another sandbox"),
    );
}

#[test]
fn original_home_scope_check_passes_the_exact_receipt_scope() {
    assert_eq!(
        check_original_home_scope("retained", |scope| scope == "retained"),
        Ok(())
    );
    assert_eq!(
        check_original_home_scope("retained", |scope| scope == "another"),
        Err("original home receipt conflicts with its allocation authority"),
    );
}

#[test]
fn home_finality_requires_the_complete_delete_acknowledgement() {
    assert_eq!(check_home_finality_acknowledgement(|| true), Ok(()));
    assert_eq!(
        check_home_finality_acknowledgement(|| false),
        Err("home absence acknowledgement belongs to another allocation"),
    );
}

#[test]
fn legacy_home_scope_requires_both_configured_routes() {
    assert!(!shared_legacy_home_scope(
        Some("local"),
        None::<&str>,
        |_, _| { panic!("missing native provider must not be queried") }
    ));
    assert!(!shared_legacy_home_scope(
        None::<&str>,
        Some("native"),
        |_, _| { panic!("missing local scope must not be queried") }
    ));
    assert!(shared_legacy_home_scope(
        Some("local"),
        Some("native"),
        |scope, provider| {
            assert_eq!((scope, provider), ("local", "native"));
            true
        }
    ));
    assert!(!shared_legacy_home_scope(
        Some("foreign"),
        Some("native"),
        |_, _| false
    ));
}

#[test]
fn home_acknowledgement_keeps_both_original_coordinates() {
    let mut comparisons = 0;
    assert!(!home_acknowledgement_matches(
        "observed",
        "expected",
        || {
            comparisons += 1;
            true
        }
    ));
    assert_eq!(comparisons, 1);
    assert!(!home_acknowledgement_matches("exact", "exact", || false));
    assert!(home_acknowledgement_matches("exact", "exact", || true));
}

#[test]
fn home_reservation_keeps_scope_and_propagates_recorded_provider_errors() {
    use HomeReservation::*;

    for (scope, requested_native, recorded, expected) in [
        (None, true, Err("scope unseen"), Ok(AssignScope)),
        (Some("fixture"), true, Ok(true), Ok(KeepScope)),
        (Some("fixture"), false, Ok(false), Ok(KeepScope)),
        (Some("fixture"), true, Ok(false), Ok(ConflictingProvider)),
        (Some("fixture"), false, Ok(true), Ok(ConflictingProvider)),
        (
            Some("fixture"),
            false,
            Err("scope unseen"),
            Err("scope unseen"),
        ),
    ] {
        let mut lookups = 0;
        let actual = classify_home_reservation(scope, requested_native, || {
            lookups += 1;
            recorded
        });
        assert_eq!(actual, expected);
        assert_eq!(lookups, u32::from(scope.is_some()));
    }
}

#[test]
fn home_provider_configuration_requires_distinct_scopes() {
    assert_eq!(
        check_home_provider_scopes(None, None),
        Err("no home storage authority is configured")
    );
    assert_eq!(
        check_home_provider_scopes(Some("fixture-a"), Some("fixture-a")),
        Err("home storage authorities are ambiguous")
    );
    assert_eq!(
        check_home_provider_scopes(Some("fixture-a"), Some("fixture-b")),
        Ok(())
    );
    assert_eq!(check_home_provider_scopes(Some("fixture-a"), None), Ok(()));
    assert_eq!(check_home_provider_scopes(None, Some("fixture-b")), Ok(()));
}

#[test]
fn recorded_home_provider_checks_local_before_native() {
    for (local, native, selected, expected_calls) in [
        (true, true, Some(false), &["local"][..]),
        (true, false, Some(false), &["local"][..]),
        (false, true, Some(true), &["local", "native"][..]),
        (false, false, None, &["local", "native"][..]),
    ] {
        let calls = RefCell::new(Vec::new());
        let actual = scoped_home_is_native(
            || {
                calls.borrow_mut().push("local");
                local
            },
            || {
                calls.borrow_mut().push("native");
                native
            },
        );
        assert_eq!(actual, selected);
        assert_eq!(calls.into_inner().as_slice(), expected_calls);
    }
}

#[test]
fn home_inventory_finishes_only_after_the_native_route() {
    assert_eq!(
        HomeInventoryRoute::Local.next(),
        Some(HomeInventoryRoute::Native)
    );
    assert_eq!(HomeInventoryRoute::Native.next(), None);
}

#[test]
fn home_inventory_rows_keep_exact_overlap_and_volume_uniqueness() {
    use HomeInventoryRoute::{Local, Native};
    use HomeInventoryRowDisposition::*;

    for (current, recorded_native, same_prior, inserted, expected, step) in [
        (Local, false, false, true, Accept, "insert"),
        (Native, true, true, false, DuplicateVolume, "insert"),
        (Native, false, true, false, SkipOverlap, "compare"),
        (Local, true, false, true, OutsideRoute, "compare"),
    ] {
        let calls = RefCell::new(Vec::new());
        let disposition = classify_home_inventory_row(
            current,
            recorded_native,
            || {
                calls.borrow_mut().push("compare");
                same_prior
            },
            || {
                calls.borrow_mut().push("insert");
                inserted
            },
        );
        assert_eq!(disposition, expected);
        assert_eq!(calls.into_inner(), vec![step]);
    }
}
