use cma_operation_runner::agent_ownership::acquisition_ops::{
    classify_acquisition_cas, owner_write_matched, renewed_owner_row, AcquisitionCasObservation,
    AcquisitionCasOutcome,
};
use cma_operation_runner::work_telemetry::{
    admission_outcome_label, admission_setup_origin_matches, admission_setup_writer,
    admission_write_family, cas_acquisition_outcome, cas_outcome_label, cas_worker_label,
    operation_label, terminal_clock_covers, terminal_outcome_label,
    transaction_external_call_count, transaction_outcome_label, transaction_phase_label,
    AdmissionOutcome, AdmissionWriteEvent, CasOutcome, CasWorker, TerminalOutcome,
    TransactionOutcome, TransactionPhase,
};
use cma_operation_runner::work_telemetry::{
    terminal_metric_registrations, TerminalMetricRegistration,
};
use cma_sandbox_domain::lease::MajorOpKind as TelemetryOperationKind;

verus! {

pub fn check_owner_write_match() {
    let exact = owner_write_matched(1);
    assert(exact); // checks owner_write_match_result with check_owner_write_match in acquisition_ops::release_accepts_the_expired_exact_token_and_only_decrements_once
    let miss = owner_write_matched(0);
    let multiple = owner_write_matched(2);
    assert(!miss && !multiple);
}

pub fn check_renewed_owner_row() {
    let missing = renewed_owner_row::<u64>(None);
    assert(missing matches Err(cma_operation_runner::agent_ownership::OwnershipError::Stale)); // checks renewed_owner_row_result with check_renewed_owner_row in acquisition_ops::renewal_preserves_the_read_fence_and_post_image_refusals
    let retained = renewed_owner_row(Some(7u64));
    assert(retained == Ok(7u64));
}

pub fn check_acquisition_cas() {
    let conflict = classify_acquisition_cas(AcquisitionCasObservation::StatementError(112));
    assert(conflict is WriteConflict); // checks acquisition_cas_result with check_acquisition_cas in acquisition_ops::acquisition_cas_preserves_driver_error_classes
    let other_statement = classify_acquisition_cas(AcquisitionCasObservation::StatementError(113));
    let uncertain = classify_acquisition_cas(AcquisitionCasObservation::Uncertain);
    let applied = classify_acquisition_cas(AcquisitionCasObservation::Applied);
    let miss = classify_acquisition_cas(AcquisitionCasObservation::Miss);
    let other = classify_acquisition_cas(AcquisitionCasObservation::Other);
    assert(other_statement is Other && uncertain is Unknown && applied is Applied
        && miss is StaleFence && other is Other);
}

pub fn check_cas_acquisition_outcome(outcome: AcquisitionCasOutcome) {
    let uncertain = cas_acquisition_outcome(AcquisitionCasOutcome::Unknown);
    assert(uncertain is Unknown); // checks cas_acquisition_outcome_result with check_cas_acquisition_outcome in work_telemetry::conditional_write_metrics_preserve_worker_and_driver_result
    assert(!(uncertain is WriteConflict));
    let conflict = cas_acquisition_outcome(AcquisitionCasOutcome::WriteConflict);
    assert(conflict is WriteConflict);
    let result = cas_acquisition_outcome(outcome);
    assert(result is StaleFence <==> outcome is StaleFence);
    assert(result is Applied <==> outcome is Applied);
}

pub fn check_cas_worker_label(worker: CasWorker) {
    proof {
        reveal_strlit("sandbox");
        reveal_strlit("workspace");
    }
    let first = cas_worker_label(CasWorker::Sandbox);
    assert(first@ == "sandbox"@); // checks cas_worker_label_result with check_cas_worker_label in work_telemetry::conditional_write_metrics_preserve_worker_and_driver_result
    let second = cas_worker_label(CasWorker::Workspace);
    assert(second@ == "workspace"@ && second@ != "sandbox"@);
    let actual = cas_worker_label(worker);
    assert(actual@ == "workspace"@ <==> worker is Workspace);
}

pub fn check_cas_outcome_label(outcome: CasOutcome) {
    proof {
        reveal_strlit("applied");
        reveal_strlit("write_conflict");
    }
    let first = cas_outcome_label(CasOutcome::Applied);
    assert(first@ == "applied"@); // checks cas_outcome_label_result with check_cas_outcome_label in work_telemetry::conditional_write_metrics_preserve_worker_and_driver_result
    let second = cas_outcome_label(CasOutcome::WriteConflict);
    assert(second@ == "write_conflict"@ && second@ != "applied"@);
    let actual = cas_outcome_label(outcome);
    assert(actual@ == "write_conflict"@ <==> outcome is WriteConflict);
}

pub fn check_transaction_phase_label(phase: TransactionPhase) {
    proof {
        reveal_strlit("a");
        reveal_strlit("c");
    }
    let first = transaction_phase_label(TransactionPhase::Admission);
    assert(first@ == "a"@); // checks transaction_phase_label_result with check_transaction_phase_label in work_telemetry::transaction_metrics_keep_every_outcome_and_count
    let second = transaction_phase_label(TransactionPhase::Commit);
    assert(second@ == "c"@ && second@ != "a"@);
    let actual = transaction_phase_label(phase);
    assert(actual@ == "c"@ <==> phase is Commit);
}

pub fn check_operation_label(operation: TelemetryOperationKind) {
    proof {
        reveal_strlit("claim_prepared_sandbox");
        reveal_strlit("provision_sandbox");
    }
    let first = operation_label(TelemetryOperationKind::ClaimPreparedSandbox);
    assert(first@ == "claim_prepared_sandbox"@); // checks operation_label_result with check_operation_label in work_telemetry::transaction_operation_and_phase_keep_their_metric_labels
    let second = operation_label(TelemetryOperationKind::ProvisionSandbox);
    assert(second@ == "provision_sandbox"@ && second@ != "claim_prepared_sandbox"@);
    let actual = operation_label(operation);
    assert(actual@ == "provision_sandbox"@ <==> operation is ProvisionSandbox);
}

pub fn check_terminal_outcome_label(outcome: TerminalOutcome) {
    proof {
        reveal_strlit("completed");
        reveal_strlit("failed");
    }
    let first = terminal_outcome_label(TerminalOutcome::Completed);
    assert(first@ == "completed"@); // checks terminal_outcome_label_result with check_terminal_outcome_label in work_telemetry::terminal_metrics_count_only_ordered_observation_delays
    let second = terminal_outcome_label(TerminalOutcome::Failed);
    assert(second@ == "failed"@ && second@ != "completed"@);
    let actual = terminal_outcome_label(outcome);
    assert(actual@ == "failed"@ <==> outcome is Failed);
}

pub fn check_transaction_outcome_label(outcome: Option<TransactionOutcome>) {
    proof {
        reveal_strlit("cancelled");
        reveal_strlit("committed");
        reveal_strlit("reconciled");
    }
    let dropped = transaction_outcome_label(None);
    assert(dropped@ == "cancelled"@); // checks transaction_outcome_label_result with check_transaction_outcome_label in work_telemetry::transaction_metrics_keep_every_outcome_and_count
    assert(dropped@ != "committed"@);
    let readback = transaction_outcome_label(Some(TransactionOutcome::ConfirmedByReadback));
    assert(readback@ == "reconciled"@);
    let actual = transaction_outcome_label(outcome);
    assert(actual@ == "committed"@ <==> outcome matches Some(TransactionOutcome::Committed));
}

pub fn check_transaction_external_call_count(count: u64) {
    let saturated = transaction_external_call_count(u64::MAX);
    assert(saturated == u64::MAX); // checks transaction_external_call_count_result with check_transaction_external_call_count in work_telemetry::transaction_metrics_keep_every_outcome_and_count
    let next = transaction_external_call_count(8);
    assert(next == 9);
    let actual = transaction_external_call_count(count);
    assert(count < u64::MAX ==> actual as int == count as int + 1);
}

pub fn check_admission_outcome_label(code: &'static str) {
    proof {
        reveal_strlit("unconfirmed");
        reveal_strlit("confirmed");
        reveal_strlit("existing");
    }
    let unavailable = admission_outcome_label(AdmissionOutcome::Unconfirmed);
    assert(unavailable@ == "unconfirmed"@); // checks admission_outcome_label_result with check_admission_outcome_label in work_telemetry::admission_metrics_use_the_last_exact_outcome
    let existing = admission_outcome_label(AdmissionOutcome::Existing);
    assert(existing@ == "existing"@ && existing@ != "confirmed"@);
    let rejected = admission_outcome_label(AdmissionOutcome::Rejected(code));
    assert(rejected@ == code@);
}

pub fn check_terminal_metric_registrations() {
    proof {
        reveal_strlit("committed");
        reveal_strlit("reconciled");
    }
    let plan = terminal_metric_registrations();
    let ghost first_is_committed = plan@[0] matches TerminalMetricRegistration::Publication(TerminalOutcome::Completed, confirmation)
        && confirmation@ == "committed"@;
    assert(first_is_committed); // checks terminal_metric_registrations_result with check_terminal_metric_registrations in work_telemetry::terminal_metrics_count_only_ordered_observation_delays
    assert(plan@[5] matches TerminalMetricRegistration::Publication(TerminalOutcome::Failed, confirmation)
        && confirmation@ == "reconciled"@);
    assert(plan@[10] == TerminalMetricRegistration::MissingTimestamp(TerminalOutcome::Cancelled));
    assert(plan@[11] == TerminalMetricRegistration::ObservationToCommit(TerminalOutcome::Cancelled));
    assert(plan@[12] is InvalidTimestamp);
}

pub fn check_terminal_clock_covers(observed_bits: u64, committed_bits: u64) {
    let nan = terminal_clock_covers(0, 0x7ff8_0000_0000_0000);
    assert(!nan); // checks terminal_clock_covers_result with check_terminal_clock_covers in work_telemetry::terminal_metrics_count_only_ordered_observation_delays
    let negative_zero = terminal_clock_covers(0, 0x8000_0000_0000_0000);
    assert(negative_zero);
    let equal = terminal_clock_covers(0x3ff0_0000_0000_0000, 0x3ff0_0000_0000_0000);
    assert(equal);
    let earlier = terminal_clock_covers(0x3ff0_0000_0000_0000, 0x3fef_ffff_ffff_ffff);
    assert(!earlier);
    let covered = terminal_clock_covers(observed_bits, committed_bits);
    assert(covered && committed_bits != 0x8000_0000_0000_0000 ==> observed_bits <= committed_bits);
}

pub fn check_admission_write_family(
    from: cma_sandbox_domain::status::AgentStatus,
    to: cma_sandbox_domain::status::AgentStatus,
    turn: Option<u64>,
) {
    use cma_sandbox_domain::status::AgentStatus;
    proof {
        reveal_strlit("idle_usage");
        reveal_strlit("publish_ready");
    }
    let in_turn = admission_write_family(AdmissionWriteEvent::Usage, Some(0));
    assert(in_turn is None); // checks admission_write_family_result with check_admission_write_family in work_telemetry::admission_write_events_require_the_actual_turn_and_status
    let idle = admission_write_family(AdmissionWriteEvent::Usage, None);
    assert(idle matches Some(label) && label@ == "idle_usage"@);
    let resumed = admission_write_family(AdmissionWriteEvent::StatusChanged { from: AgentStatus::Restarting, to: AgentStatus::Ready }, turn);
    assert(resumed matches Some(label) && label@ == "publish_ready"@);
    let actual = admission_write_family(AdmissionWriteEvent::StatusChanged { from, to }, turn);
    assert(actual is Some <==> (from is Starting || from is Restarting) && to is Ready);
}

pub fn check_admission_setup_writer(writer: &str) {
    proof { reveal_strlit("onboarding_setup"); reveal_strlit("onboarding"); }
    let rejected = admission_setup_writer("onboarding");
    assert(!rejected); // checks admission_setup_writer_result with check_admission_setup_writer in work_telemetry::admission_writer_trace_keeps_exact_origin_and_log_order
    let accepted = admission_setup_writer("onboarding_setup");
    assert(accepted);
    let actual = admission_setup_writer(writer);
    assert(writer@ == "onboarding_setup"@ ==> actual);
}

pub fn check_admission_setup_origin_matches(active_turn: Option<u64>, sequence: u64, origin: &[u8]) {
    let prefix: &[u8; 8] = b"command:";
    assert(prefix@.take(8) =~= (b"command:")@);
    let foreign = admission_setup_origin_matches(Some(7), 8, prefix);
    assert(!foreign); // checks admission_setup_origin_result with check_admission_setup_origin_matches in work_telemetry::admission_writer_trace_keeps_exact_origin_and_log_order
    let exact = admission_setup_origin_matches(Some(7), 7, prefix);
    assert(exact);
    let actual = admission_setup_origin_matches(active_turn, sequence, origin);
    assert(actual ==> origin@.take(8) == (b"command:")@);
}

}
