use cma_sandbox_contract::error::{startup_failure_label, RuntimeStartupFailureClass};
use cma_sandbox_contract::receiver_settlement::{
    failure_label, transient_failure, ReceiverSettlementFailure as Failure,
};
use cma_sandbox_contract::sandbox_metrics::{
    metric_endpoint, metric_identity_label, metric_series_name, metric_stream_code, volume_metric,
    SourceMetric as Metric,
};
use vstd::prelude::*;

include!("contract_access_client.rs");
mod warm_pool_qualification_client;
mod prompt_permission_client;
mod runtime_request_audit_client;
mod native_pool_client;
mod home_receipt_client;
mod create_allocation_client;
mod recovery_reopen_diagnostics_client;
mod capacity_recovery_client;
mod owner_control_client;
mod adapter_error_client;
mod adapter_default_rules_client;
mod stale_fence_client;
mod startup_equality_client;
mod metrics_category_client;
mod admission_rules_client;
mod admitted_error_client;
mod custody_client;
mod conversation_delivery_rules_client;
mod custody_rules_client;
mod ingress_diagnostic_text_client;
mod ingress_failure_client;
mod sizing_rules_client;
mod ingress_root_storage_client;
mod ingress_watch_client;
mod file_receiver_retry_client;
mod deliverable_output_client;
mod file_read_diagnostics_client;
mod tool_diff_client;
mod workspace_prepare_observation_client;
mod native_authority_client;
mod provider_finality_client;
mod provider_receipts_client;
mod provider_selection_client;
mod workspace_removal_client;
mod runtime_output_ack_error_client;
mod runtime_output_rules_client;

verus! {

pub fn check_startup_failure_label(class: RuntimeStartupFailureClass) {
    use RuntimeStartupFailureClass::*;

    let label = class.as_str();
    let ghost expected = match class {
        ExitedBeforeServing => "exited_before_serving",
        OutOfMemory => "out_of_memory",
        Terminated => "terminated",
    };
    assert(label@ == expected@); // checks startup_failure_label with check_startup_failure_label in boundary::errors::startup_class_keeps_its_literal_tag_and_formatter_behavior

    assert(startup_failure_label(ExitedBeforeServing, "exited_before_serving"));
    assert(!startup_failure_label(ExitedBeforeServing, "early_exit"));
    assert(startup_failure_label(OutOfMemory, "out_of_memory"));
    assert(!startup_failure_label(OutOfMemory, "terminated"));
    assert(startup_failure_label(Terminated, "terminated"));
    assert(!startup_failure_label(Terminated, "out_of_memory"));
}

pub fn check_runtime_lifecycle_running(value: &cma_sandbox_contract::runtime::RuntimeLifecycle) {
    use cma_sandbox_contract::runtime::runtime_state_is_running;
    let running = value.is_running();
    assert(running == runtime_state_is_running(vstd::utf8::encode_utf8(value.state@))); // checks runtime_lifecycle_running_rule with check_runtime_lifecycle_running in boundary::decisions::running_state_ignores_ascii_case_only
}

pub fn check_runtime_state_is_running(bytes: &[u8]) {
    use cma_sandbox_contract::runtime::{check_running_state, runtime_state_is_running};

    let running = check_running_state(bytes);
    let ghost state = bytes@;
    let ghost expected = state.len() == 7
        && (state[0] == b'R' || state[0] == b'r')
        && (state[1] == b'U' || state[1] == b'u')
        && (state[2] == b'N' || state[2] == b'n')
        && (state[3] == b'N' || state[3] == b'n')
        && (state[4] == b'I' || state[4] == b'i')
        && (state[5] == b'N' || state[5] == b'n')
        && (state[6] == b'G' || state[6] == b'g');
    proof {
        let lowercase = seq![b'r', b'u', b'n', b'n', b'i', b'n', b'g'];
        if state.len() == 7 && (forall |i: int| 0 <= i < 7 ==>
            (state[i] == lowercase[i] || state[i] as int + 32 == lowercase[i] as int)) {
            assert(state[0] == b'r' || state[0] == b'R');
            assert(state[1] == b'u' || state[1] == b'U');
            assert(state[2] == b'n' || state[2] == b'N');
            assert(state[3] == b'n' || state[3] == b'N');
            assert(state[4] == b'i' || state[4] == b'I');
            assert(state[5] == b'n' || state[5] == b'N');
            assert(state[6] == b'g' || state[6] == b'G');
        }
        if expected {
            assert forall |i: int| 0 <= i < 7 implies
                (state[i] == lowercase[i] || state[i] as int + 32 == lowercase[i] as int)
                by {
                    if i == 0 {} else if i == 1 {} else if i == 2 {} else if i == 3 {}
                    else if i == 4 {} else if i == 5 {} else { assert(i == 6); }
                };
        }
    }
    assert(running == expected); // checks runtime_state_is_running with check_runtime_state_is_running in boundary::decisions::running_state_ignores_ascii_case_only

    let mixed = [b'R', b'U', b'n', b'N', b'i', b'N', b'G'];
    let mixed_case = check_running_state(&mixed);
    assert(mixed_case);
    let changed_bytes = [b'r', b'U', b'n', b'N', b'i', b'N', b'x'];
    let changed = check_running_state(&changed_bytes);
    assert(changed_bytes@.len() == 7 && changed_bytes@[6] == b'x');
    assert(!changed);
    let truncated = check_running_state(b"rUnNiN");
    assert(!truncated);
    assert(runtime_state_is_running(mixed@));
    assert(!runtime_state_is_running(b"running "@));
}

pub fn check_running_image_rule(observed: &str, manifest: &str, config: &str) {
    use cma_sandbox_contract::runtime_startup_policy::{
        image_bytes_match_at_rule, running_image_matches, running_image_rule,
    };
    use vstd::string::StringSliceAdditionalSpecFns;
    use vstd::utf8::encode_utf8;

    let matches = running_image_matches(observed, manifest, config);
    let ghost image = observed.spec_bytes();
    let ghost manifest_bytes = manifest.spec_bytes();
    let ghost config_bytes = config.spec_bytes();
    assert(b"docker-pullable://"@.len() == 18);
    assert(b"containerd://"@.len() == 13);
    assert(b"docker://"@.len() == 9);
    let ghost manifest_matches = if image_bytes_match_at_rule(image, 0, b"docker-pullable://"@) {
        image.len() == manifest_bytes.len() + 18
            && image_bytes_match_at_rule(image, 18, manifest_bytes)
    } else {
        image.len() == manifest_bytes.len() && image_bytes_match_at_rule(image, 0, manifest_bytes)
    };
    let ghost config_matches = if image_bytes_match_at_rule(image, 0, b"containerd://"@) {
        image.len() == config_bytes.len() + 13 && image_bytes_match_at_rule(image, 13, config_bytes)
    } else if image_bytes_match_at_rule(image, 0, b"docker://"@) {
        image.len() == config_bytes.len() + 9 && image_bytes_match_at_rule(image, 9, config_bytes)
    } else {
        image.len() == config_bytes.len() && image_bytes_match_at_rule(image, 0, config_bytes)
    };
    assert(matches == (manifest_matches || config_matches)); // checks running_image_rule with check_running_image_rule in boundary::decisions::running_image_accepts_only_the_expected_literal_identity

    proof {
        reveal_strlit("");
        reveal_strlit("a");
    }
    assert(""@ =~= Seq::<char>::empty());
    assert("a"@ =~= seq!['a']);
    assert(encode_utf8(Seq::<char>::empty()).len() == 0) by (compute);
    assert(encode_utf8(seq!['a']).len() == 1) by (compute);
    assert("".spec_bytes().len() == 0);
    assert("a".spec_bytes().len() == 1);
    assert(running_image_rule("", "a", ""));
    assert(running_image_rule("", "", "a"));
    assert(!running_image_rule("", "a", "a"));

    let config_only = running_image_matches("", "a", "");
    assert(config_only);
    let manifest_only = running_image_matches("", "", "a");
    assert(manifest_only);
    let neither = running_image_matches("", "a", "a");
    assert(!neither);
}

pub fn check_image_bytes_match_at(observed: &[u8], start: usize, expected: &[u8]) {
    use cma_sandbox_contract::runtime_startup_policy::{
        check_image_bytes_at, image_bytes_match_at_rule,
    };

    let matches = check_image_bytes_at(observed, start, expected);
    let ghost start_at = start as int;
    let ghost exact = start_at + expected@.len() <= observed@.len()
        && forall |i: int| 0 <= i < expected@.len() ==>
            observed@[start_at + i] == #[trigger] expected@[i];
    assert(matches == exact); // checks image_bytes_match_at_rule with check_image_bytes_match_at in boundary::decisions::running_image_accepts_only_the_expected_literal_identity

    let ghost image_bytes = seq![0u8, 255u8];
    let ghost empty = Seq::<u8>::empty();
    assert(image_bytes_match_at_rule(image_bytes, 2, empty));
    assert(!image_bytes_match_at_rule(image_bytes, 3, empty));

    let image = [0u8, 255u8];
    let exact_suffix = check_image_bytes_at(&image, 1, &[255u8]);
    assert(exact_suffix);
    let different_byte = check_image_bytes_at(&image, 1, &[254u8]);
    assert(!different_byte);
    let past_end = check_image_bytes_at(&image, 2, &[255u8]);
    assert(!past_end);
    let empty_suffix = check_image_bytes_at(&image, 2, &[]);
    assert(empty_suffix);
    let invalid_offset = check_image_bytes_at(&image, 3, &[]);
    assert(!invalid_offset);
}

pub fn check_failure_label(failure: Failure) {
    let label = failure.as_str();
    let ghost expected = match failure {
        Failure::Deadline => "deadline",
        Failure::Unavailable => "unavailable",
        Failure::IncompatibleProtocol => "incompatible_protocol",
        Failure::Invalid => "invalid",
        Failure::AuthorityLost => "authority_lost",
        Failure::Unclassified => "unclassified",
    };
    assert(label@ == expected@); // checks failure_label with check_failure_label in boundary::decisions::receiver_settlement_labels_and_transience

    assert(failure_label(Failure::Deadline, "deadline"));
    assert(!failure_label(Failure::Deadline, "Deadline"));
}

pub fn check_transient_failure(failure: Failure) {
    let transient = failure.is_transient();
    let ghost expected = match failure {
        Failure::Deadline | Failure::Unavailable => true,
        Failure::IncompatibleProtocol
        | Failure::Invalid
        | Failure::AuthorityLost
        | Failure::Unclassified => false,
    };
    assert(transient == expected); // checks transient_failure with check_transient_failure in boundary::decisions::receiver_settlement_labels_and_transience

    assert(transient_failure(Failure::Unavailable, true));
    assert(!transient_failure(Failure::IncompatibleProtocol, true));
}

pub fn check_metric_series_name() {
    let capacity = Metric::VolumeCapacity.name();
    assert(capacity@ == "kubelet_volume_stats_capacity_bytes"@); // checks metric_series_name with check_metric_series_name in boundary::decisions::metric_selectors_and_labels_keep_their_literal_contract
    let used = Metric::VolumeUsed.name();
    assert(used@ == "kubelet_volume_stats_used_bytes"@);
    let cpu = Metric::CpuCounter.name();
    assert(cpu@ == "container_cpu_usage_seconds_total"@);
    let memory = Metric::WorkingSet.name();
    assert(memory@ == "container_memory_working_set_bytes"@);
    assert(metric_series_name(Metric::VolumeCapacity, "kubelet_volume_stats_capacity_bytes"));
    assert(!metric_series_name(Metric::VolumeCapacity, "kubelet_volume_stats_used_bytes"));
}

pub fn check_volume_metric() {
    let capacity = Metric::VolumeCapacity.is_volume();
    assert(capacity); // checks volume_metric with check_volume_metric in boundary::decisions::metric_selectors_and_labels_keep_their_literal_contract
    let used = Metric::VolumeUsed.is_volume();
    assert(used);
    let cpu = Metric::CpuCounter.is_volume();
    assert(!cpu);
    let memory = Metric::WorkingSet.is_volume();
    assert(!memory);
    assert(volume_metric(Metric::VolumeCapacity, true));
    assert(!volume_metric(Metric::WorkingSet, true));
}

pub fn check_metric_stream_code() {
    let capacity = Metric::VolumeCapacity.usage_stream_code();
    assert(capacity@ == "cma.sandbox.disk.pvc_capacity_gib_seconds"@); // checks metric_stream_code with check_metric_stream_code in boundary::decisions::metric_selectors_and_labels_keep_their_literal_contract
    let used = Metric::VolumeUsed.usage_stream_code();
    assert(used@ == "cma.sandbox.disk.pvc_used_gib_seconds"@);
    let cpu = Metric::CpuCounter.usage_stream_code();
    assert(cpu@ == "cma.sandbox.cpu.runtime_core_seconds"@);
    let memory = Metric::WorkingSet.usage_stream_code();
    assert(memory@ == "cma.sandbox.ram.working_set_gib_seconds"@);
    assert(metric_stream_code(Metric::VolumeCapacity, "cma.sandbox.disk.pvc_capacity_gib_seconds"));
    assert(!metric_stream_code(Metric::VolumeCapacity, "cma.sandbox.disk.pvc_used_gib_seconds"));
}

pub fn check_metric_identity_label() {
    let capacity = Metric::VolumeCapacity.identity_label();
    assert(capacity@ == "persistentvolumeclaim"@); // checks metric_identity_label with check_metric_identity_label in boundary::decisions::metric_selectors_and_labels_keep_their_literal_contract
    let used = Metric::VolumeUsed.identity_label();
    assert(used@ == "persistentvolumeclaim"@);
    let cpu = Metric::CpuCounter.identity_label();
    assert(cpu@ == "pod"@);
    let memory = Metric::WorkingSet.identity_label();
    assert(memory@ == "pod"@);
    assert(metric_identity_label(Metric::VolumeCapacity, "persistentvolumeclaim"));
    assert(!metric_identity_label(Metric::VolumeCapacity, "pod"));
}

pub fn check_metric_endpoint() {
    let capacity = Metric::VolumeCapacity.metrics_path();
    assert(capacity@ == "/metrics"@); // checks metric_endpoint with check_metric_endpoint in boundary::decisions::metric_selectors_and_labels_keep_their_literal_contract
    let used = Metric::VolumeUsed.metrics_path();
    assert(used@ == "/metrics"@);
    let cpu = Metric::CpuCounter.metrics_path();
    assert(cpu@ == "/metrics/resource"@);
    let memory = Metric::WorkingSet.metrics_path();
    assert(memory@ == "/metrics/resource"@);
    assert(metric_endpoint(Metric::VolumeCapacity, "/metrics"));
    assert(!metric_endpoint(Metric::VolumeCapacity, "/metrics/resource"));
}


pub fn check_startup_readback_matches(
    expectation: cma_sandbox_contract::runtime_startup_policy::RetainedStartupPolicyExpectation,
    contract: &str,
    recovery: bool,
) {
    use cma_sandbox_contract::runtime_startup_policy::{
        RetainedStartupPolicyExpectation as Expectation, startup_readback_matches,
    };

    let actual = expectation.matches(contract, recovery);
    let ghost expected = match expectation {
        Expectation::Contract4 => !recovery && contract@ == "4"@,
        Expectation::HistoricalJournal { enabled } => recovery == enabled,
    };
    assert(actual == expected); // checks startup_readback_matches with check_startup_readback_matches in boundary::decisions::startup_policy_matches_only_the_admitted_readback

    assert(startup_readback_matches(Expectation::Contract4, "4", false, true));
    assert(startup_readback_matches(Expectation::Contract4, "3", false, false));
    assert(startup_readback_matches(Expectation::Contract4, "04", false, false));
    assert(startup_readback_matches(Expectation::Contract4, "4", true, false));
    assert(startup_readback_matches(Expectation::HistoricalJournal { enabled: false }, "3", false, true));
    assert(startup_readback_matches(Expectation::HistoricalJournal { enabled: true }, "4", false, false));
}


pub fn check_connection_service_matches() {
    use cma_sandbox_contract::agent_provider::{connection_service_matches, ModelConnectionServices};

    let services = ModelConnectionServices {
        managed: "Managed",
        legacy_managed: "old-managed",
        subscription: " subscription ",
    };
    let subscription = services.contains(" subscription ");
    assert(subscription); // checks connection_service_matches with check_connection_service_matches in boundary::decisions::connection_service_names_are_exact
    let managed = services.contains("Managed");
    assert(managed);
    let legacy = services.contains("old-managed");
    assert(legacy);
    let different_case = services.contains("managed");
    assert(!different_case);
    let trimmed = services.contains("subscription");
    assert(!trimmed);
    let empty = services.contains("");
    assert(!empty);

    assert(connection_service_matches(services, " subscription ", true));
    assert(connection_service_matches(services, "subscription", false));
}


pub fn check_valid_metric_label() {
    use cma_sandbox_contract::sandbox_metrics::{label, valid_metric_label};
    use vstd::string::StringSliceAdditionalSpecFns;
    use vstd::utf8::encode_utf8;

    proof { reveal_strlit("."); }
    assert("."@ =~= seq!['.']);
    assert(('.' as u32) == 46);
    assert((46u32 & 127u32) == 46u32) by (bit_vector);
    assert(encode_utf8(seq!['.']) =~= seq![b'.']) by (compute);
    assert(".".spec_bytes() =~= seq![b'.']);

    proof { reveal_strlit(""); }
    assert(""@ =~= Seq::<char>::empty());
    assert("".spec_bytes().len() == 0);

    let dot = label(".");
    assert(dot); // checks valid_metric_label with check_valid_metric_label in boundary::decisions::metric_selectors_and_labels_keep_their_literal_contract
    let empty = label("");
    assert(!empty);
    assert(valid_metric_label(".", true));
    assert(valid_metric_label("", false));
}

pub fn check_binding_stage_name(stage: cma_sandbox_contract::binding_diagnostics::Stage) {
    use cma_sandbox_contract::binding_diagnostics::{binding_stage_name, Stage};

    let name = stage.name();
    let ghost expected = match stage {
        Stage::DurableRead => "durable_read",
        Stage::Adoption => "adoption",
        Stage::NativeIdentity => "native_identity",
        Stage::NativeReadiness => "native_readiness",
        Stage::NativeAssignment => "native_assignment",
        Stage::TransportWait => "transport_wait",
        Stage::Status => "status",
        Stage::FinalLossObservation => "final_loss_observation",
        Stage::InterruptionObservation => "interruption_observation",
        Stage::Transaction => "transaction",
    };
    assert(name@ == expected@); // checks binding_stage_name with check_binding_stage_name in boundary::decisions::binding_diagnostic_stage_names_are_exact

    assert(binding_stage_name(Stage::DurableRead, "durable_read"));
    assert(!binding_stage_name(Stage::DurableRead, "DurableRead"));
}

pub fn check_binding_outcome_name(outcome: cma_sandbox_contract::binding_diagnostics::Outcome) {
    use cma_sandbox_contract::binding_diagnostics::{binding_outcome_name, Outcome};

    let name = outcome.name();
    let ghost expected = match outcome {
        Outcome::Complete => "complete",
        Outcome::Absent => "absent",
        Outcome::Refused => "refused",
        Outcome::Unavailable => "unavailable",
        Outcome::Capacity => "capacity",
        Outcome::Conflict => "conflict",
        Outcome::Corrupt => "corrupt",
        Outcome::Superseded => "superseded",
        Outcome::NotEligible => "not_eligible",
        Outcome::RecoveryScheduled => "recovery_scheduled",
        Outcome::Failed => "failed",
        Outcome::Deadline => "deadline",
        Outcome::Cancelled => "cancelled",
    };
    assert(name@ == expected@); // checks binding_outcome_name with check_binding_outcome_name in boundary::decisions::binding_diagnostic_outcome_names_are_exact

    assert(binding_outcome_name(Outcome::Complete, "complete"));
    assert(!binding_outcome_name(Outcome::Complete, "Complete"));
}

pub fn check_file_read_stage_label(stage: cma_sandbox_contract::file_read_diagnostics::Stage) {
    use cma_sandbox_contract::file_read_diagnostics::{file_read_stage_label, Stage};

    let label = stage.label();
    let ghost expected = match stage {
        Stage::Authorization => "auth",
        Stage::RuntimeStatus => "runtime_status",
        Stage::HomeBeforeStatus => "home_before_status",
        Stage::HomeAfterStatus => "home_after_status",
        Stage::RuntimeRead => "runtime_read",
        Stage::ReadBinding => "read_binding",
        Stage::ReadBindingReused => "read_binding_reused",
        Stage::ReadPolicy => "read_policy",
        Stage::ReceiptValidation => "receipt_validation",
        Stage::StatusEndpoint => "status_endpoint",
        Stage::ReadEndpoint => "read_endpoint",
        Stage::StatusControl => "status_control",
        Stage::ReadControl => "read_control",
        Stage::StatusPostValidation => "status_post_validation",
        Stage::FinalFence => "final_fence",
    };
    assert(label@ == expected@); // checks file_read_stage_label with check_file_read_stage_label in boundary::decisions::file_read_diagnostic_stage_labels_are_exact

    assert(file_read_stage_label(Stage::Authorization, "auth"));
    assert(!file_read_stage_label(Stage::Authorization, "authorization"));
}

pub fn check_file_read_outcome_label(outcome: cma_sandbox_contract::file_read_diagnostics::Outcome) {
    use cma_sandbox_contract::file_read_diagnostics::{file_read_outcome_label, Outcome};

    let label = outcome.label();
    let ghost expected = match outcome {
        Outcome::Completed => "completed",
        Outcome::Error => "error",
        Outcome::Cancelled => "cancelled",
    };
    assert(label@ == expected@); // checks file_read_outcome_label with check_file_read_outcome_label in boundary::decisions::file_read_diagnostic_outcome_labels_are_exact

    assert(file_read_outcome_label(Outcome::Completed, "completed"));
    assert(!file_read_outcome_label(Outcome::Completed, "complete"));
}

pub fn check_reported_tool_exit_code(
    frame: cma_sandbox_contract::conversation::ToolExitCodeFrame,
) {
    use cma_sandbox_contract::conversation::{
        check_reported_exit_code, reported_tool_exit_code_rule, ToolExitCodeFrame as Frame,
        ToolExitCodeKind as Kind,
    };

    let ghost input = frame;
    let actual = check_reported_exit_code(frame);
    let ghost expected: Option<i32> = match input {
        Frame::ToolCall {
            kind: Kind::Execute,
            raw_exit_code: Some(code),
        } => {
            if -2_147_483_648 <= code as int && code as int <= 2_147_483_647 {
                Some(code as i32)
            } else {
                None
            }
        }
        Frame::ToolCallUpdate {
            kind: None,
            raw_exit_code: Some(code),
        } => {
            if -2_147_483_648 <= code as int && code as int <= 2_147_483_647 {
                Some(code as i32)
            } else {
                None
            }
        }
        Frame::ToolCallUpdate {
            kind: Some(Kind::Execute),
            raw_exit_code: Some(code),
        } => {
            if -2_147_483_648 <= code as int && code as int <= 2_147_483_647 {
                Some(code as i32)
            } else {
                None
            }
        }
        Frame::ToolCall { .. } => None,
        Frame::ToolCallUpdate { .. } => None,
        Frame::Other => None,
    };
    assert(actual == expected); // checks reported_tool_exit_code_rule with check_reported_tool_exit_code in boundary::decisions::only_execute_tool_updates_report_an_integral_exit_code

    assert(reported_tool_exit_code_rule(
        Frame::ToolCall {
            kind: Kind::Execute,
            raw_exit_code: Some(-2_147_483_648i64),
        },
        Some(i32::MIN),
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCall {
            kind: Kind::Execute,
            raw_exit_code: Some(-2_147_483_648i64),
        },
        None,
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCall {
            kind: Kind::Execute,
            raw_exit_code: Some(-2_147_483_649i64),
        },
        None,
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCall {
            kind: Kind::Execute,
            raw_exit_code: Some(-2_147_483_649i64),
        },
        Some(i32::MIN),
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCall {
            kind: Kind::Execute,
            raw_exit_code: Some(2_147_483_647i64),
        },
        Some(i32::MAX),
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCall {
            kind: Kind::Execute,
            raw_exit_code: Some(2_147_483_647i64),
        },
        None,
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCall {
            kind: Kind::Execute,
            raw_exit_code: Some(2_147_483_648i64),
        },
        None,
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCall {
            kind: Kind::Execute,
            raw_exit_code: Some(2_147_483_648i64),
        },
        Some(i32::MAX),
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCall {
            kind: Kind::Execute,
            raw_exit_code: None,
        },
        None,
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCall {
            kind: Kind::Execute,
            raw_exit_code: None,
        },
        Some(0i32),
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCall {
            kind: Kind::Other,
            raw_exit_code: Some(0i64),
        },
        None,
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCall {
            kind: Kind::Other,
            raw_exit_code: Some(0i64),
        },
        Some(0i32),
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: None,
            raw_exit_code: Some(-2_147_483_648i64),
        },
        Some(i32::MIN),
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: None,
            raw_exit_code: Some(-2_147_483_648i64),
        },
        None,
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: None,
            raw_exit_code: Some(-2_147_483_649i64),
        },
        None,
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: None,
            raw_exit_code: Some(-2_147_483_649i64),
        },
        Some(i32::MIN),
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: None,
            raw_exit_code: Some(2_147_483_647i64),
        },
        Some(i32::MAX),
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: None,
            raw_exit_code: Some(2_147_483_647i64),
        },
        None,
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: None,
            raw_exit_code: Some(2_147_483_648i64),
        },
        None,
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: None,
            raw_exit_code: Some(2_147_483_648i64),
        },
        Some(i32::MAX),
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: None,
            raw_exit_code: None,
        },
        None,
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: None,
            raw_exit_code: None,
        },
        Some(0i32),
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: Some(Kind::Execute),
            raw_exit_code: Some(-2_147_483_648i64),
        },
        Some(i32::MIN),
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: Some(Kind::Execute),
            raw_exit_code: Some(-2_147_483_648i64),
        },
        None,
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: Some(Kind::Execute),
            raw_exit_code: Some(-2_147_483_649i64),
        },
        None,
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: Some(Kind::Execute),
            raw_exit_code: Some(-2_147_483_649i64),
        },
        Some(i32::MIN),
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: Some(Kind::Execute),
            raw_exit_code: Some(2_147_483_647i64),
        },
        Some(i32::MAX),
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: Some(Kind::Execute),
            raw_exit_code: Some(2_147_483_647i64),
        },
        None,
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: Some(Kind::Execute),
            raw_exit_code: Some(2_147_483_648i64),
        },
        None,
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: Some(Kind::Execute),
            raw_exit_code: Some(2_147_483_648i64),
        },
        Some(i32::MAX),
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: Some(Kind::Execute),
            raw_exit_code: None,
        },
        None,
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: Some(Kind::Execute),
            raw_exit_code: None,
        },
        Some(0i32),
    ));
    assert(reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: Some(Kind::Other),
            raw_exit_code: Some(0i64),
        },
        None,
    ));
    assert(!reported_tool_exit_code_rule(
        Frame::ToolCallUpdate {
            kind: Some(Kind::Other),
            raw_exit_code: Some(0i64),
        },
        Some(0i32),
    ));
    assert(reported_tool_exit_code_rule(Frame::Other, None));
    assert(!reported_tool_exit_code_rule(Frame::Other, Some(0i32)));
}

pub fn check_reported_tool_exit_code_literals() {
    use cma_sandbox_contract::conversation::{
        check_reported_exit_code, ToolExitCodeFrame as Frame, ToolExitCodeKind as Kind,
    };

    let call_min = check_reported_exit_code(Frame::ToolCall {
        kind: Kind::Execute,
        raw_exit_code: Some(-2_147_483_648i64),
    });
    assert(call_min == Some(i32::MIN));
    let call_below = check_reported_exit_code(Frame::ToolCall {
        kind: Kind::Execute,
        raw_exit_code: Some(-2_147_483_649i64),
    });
    assert(call_below is None);
    let call_max = check_reported_exit_code(Frame::ToolCall {
        kind: Kind::Execute,
        raw_exit_code: Some(2_147_483_647i64),
    });
    assert(call_max == Some(i32::MAX));
    let call_above = check_reported_exit_code(Frame::ToolCall {
        kind: Kind::Execute,
        raw_exit_code: Some(2_147_483_648i64),
    });
    assert(call_above is None);
    let call_missing = check_reported_exit_code(Frame::ToolCall {
        kind: Kind::Execute,
        raw_exit_code: None,
    });
    assert(call_missing is None);
    let call_other_kind = check_reported_exit_code(Frame::ToolCall {
        kind: Kind::Other,
        raw_exit_code: Some(0i64),
    });
    assert(call_other_kind is None);
    let update_none_min = check_reported_exit_code(Frame::ToolCallUpdate {
        kind: None,
        raw_exit_code: Some(-2_147_483_648i64),
    });
    assert(update_none_min == Some(i32::MIN));
    let update_none_below = check_reported_exit_code(Frame::ToolCallUpdate {
        kind: None,
        raw_exit_code: Some(-2_147_483_649i64),
    });
    assert(update_none_below is None);
    let update_none_above = check_reported_exit_code(Frame::ToolCallUpdate {
        kind: None,
        raw_exit_code: Some(2_147_483_648i64),
    });
    assert(update_none_above is None);
    let update_none_missing = check_reported_exit_code(Frame::ToolCallUpdate {
        kind: None,
        raw_exit_code: None,
    });
    assert(update_none_missing is None);
    let update_exec_min = check_reported_exit_code(Frame::ToolCallUpdate {
        kind: Some(Kind::Execute),
        raw_exit_code: Some(-2_147_483_648i64),
    });
    assert(update_exec_min == Some(i32::MIN));
    let update_exec_below = check_reported_exit_code(Frame::ToolCallUpdate {
        kind: Some(Kind::Execute),
        raw_exit_code: Some(-2_147_483_649i64),
    });
    assert(update_exec_below is None);
    let update_exec_above = check_reported_exit_code(Frame::ToolCallUpdate {
        kind: Some(Kind::Execute),
        raw_exit_code: Some(2_147_483_648i64),
    });
    assert(update_exec_above is None);
    let update_exec_missing = check_reported_exit_code(Frame::ToolCallUpdate {
        kind: Some(Kind::Execute),
        raw_exit_code: None,
    });
    assert(update_exec_missing is None);
    let update_other_kind = check_reported_exit_code(Frame::ToolCallUpdate {
        kind: Some(Kind::Other),
        raw_exit_code: Some(0i64),
    });
    assert(update_other_kind is None);
    let other_frame = check_reported_exit_code(Frame::Other);
    assert(other_frame is None);
}

}

mod metrics_export_client;

mod inventory_cursor_client;
mod runtime_retirement_client;

mod inspection_admission_client;

mod authority_client;
mod authority_evidence_client;
mod ownership_counter_client;
mod receiver_failure_client;
mod settlement_client;

mod home_inventory_client;

mod home_receipts_client;

mod home_routing_client;

mod home_snapshot_client;

mod home_snapshot_job_client;

mod home_snapshot_view_client;

mod released_runtime_client;

mod transport_authority_client;

mod desktop_owner_client;

mod binding_timing_client;
