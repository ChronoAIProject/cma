use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn cas_acquisition_outcome_result(outcome: AcquisitionCasOutcome, result: CasOutcome) -> bool {
    &&& (result is Applied <==> outcome is Applied)
    &&& (result is StaleFence <==> outcome is StaleFence)
    &&& (result is WriteConflict <==> outcome is WriteConflict)
    &&& (result is Unknown <==> outcome is Unknown)
    &&& (result is Other <==> outcome is Other)
}

pub open spec fn cas_worker_label_result(worker: CasWorker, result: &str) -> bool {
    &&& (result@ == "sandbox"@ <==> worker is Sandbox)
    &&& (result@ == "workspace"@ <==> worker is Workspace)
    &&& (result@ == "agent"@ <==> worker is Agent)
    &&& (result@ == "outbox"@ <==> worker is Outbox)
    &&& (result@ == "ownership"@ <==> worker is Ownership)
    &&& (result@ == "reconciliation"@ <==> worker is Reconciliation)
}

pub open spec fn cas_outcome_label_result(outcome: CasOutcome, result: &str) -> bool {
    &&& (result@ == "applied"@ <==> outcome is Applied)
    &&& (result@ == "write_conflict"@ <==> outcome is WriteConflict)
    &&& (result@ == "stale_fence"@ <==> outcome is StaleFence)
    &&& (result@ == "superseded"@ <==> outcome is Superseded)
    &&& (result@ == "unknown"@ <==> outcome is Unknown)
    &&& (result@ == "other"@ <==> outcome is Other)
}

pub open spec fn transaction_phase_label_result(phase: TransactionPhase, result: &str) -> bool {
    &&& (result@ == "a"@ <==> phase is Admission)
    &&& (result@ == "c"@ <==> phase is Commit)
    &&& (result@ == "r"@ <==> phase is Rollback)
}

pub open spec fn operation_label_result(operation: MajorOpKind, result: &str) -> bool {
    &&& (result@ == "claim_prepared_sandbox"@ <==> operation is ClaimPreparedSandbox)
    &&& (result@ == "provision_sandbox"@ <==> operation is ProvisionSandbox)
    &&& (result@ == "create_workspace"@ <==> operation is CreateWorkspace)
    &&& (result@ == "remove_workspace"@ <==> operation is RemoveWorkspace)
    &&& (result@ == "start_agent"@ <==> operation is StartAgent)
    &&& (result@ == "turn"@ <==> operation is Turn)
    &&& (result@ == "stop_agent"@ <==> operation is StopAgent)
    &&& (result@ == "restart_agent"@ <==> operation is RestartAgent)
    &&& (result@ == "delete_agent"@ <==> operation is DeleteAgent)
    &&& (result@ == "pause_sandbox"@ <==> operation is PauseSandbox)
    &&& (result@ == "revive_sandbox"@ <==> operation is ReviveSandbox)
    &&& (result@ == "update_sandbox_image"@ <==> operation is UpdateSandboxImage)
    &&& (result@ == "retire_sandbox"@ <==> operation is RetireSandbox)
}

pub open spec fn terminal_outcome_label_result(outcome: TerminalOutcome, result: &str) -> bool {
    &&& (result@ == "completed"@ <==> outcome is Completed)
    &&& (result@ == "failed"@ <==> outcome is Failed)
    &&& (result@ == "cancelled"@ <==> outcome is Cancelled)
}

pub open spec fn transaction_outcome_label_result(outcome: Option<TransactionOutcome>, result: &str) -> bool {
    &&& (result@ == "cancelled"@ <==> outcome is None)
    &&& (result@ == "committed"@ <==> outcome matches Some(TransactionOutcome::Committed))
    &&& (result@ == "reconciled"@ <==> outcome matches Some(TransactionOutcome::ConfirmedByReadback))
    &&& (result@ == "refused"@ <==> outcome matches Some(TransactionOutcome::Refused))
    &&& (result@ == "aborted"@ <==> outcome matches Some(TransactionOutcome::Aborted))
    &&& (result@ == "unconfirmed"@ <==> outcome matches Some(TransactionOutcome::Unconfirmed))
}

pub open spec fn transaction_external_call_count_result(count: u64, result: u64) -> bool {
    result as int == if count < u64::MAX { count as int + 1 } else { u64::MAX as int }
}

pub open spec fn admission_outcome_label_result(outcome: AdmissionOutcome, result: &str) -> bool {
    &&& (outcome is Cancelled ==> result@ == "cancelled"@)
    &&& (outcome is Confirmed ==> result@ == "confirmed"@)
    &&& (outcome is Created ==> result@ == "created"@)
    &&& (outcome is Existing ==> result@ == "existing"@)
    &&& (outcome is Unconfirmed ==> result@ == "unconfirmed"@)
    &&& (outcome matches AdmissionOutcome::Rejected(code) ==> result@ == code@)
}

pub open spec fn terminal_outcome_registrations(
    entries: Seq<TerminalMetricRegistration>, start: int, outcome: TerminalOutcome,
) -> bool {
    &&& (entries[start] matches TerminalMetricRegistration::Publication(actual, confirmation)
        && actual == outcome && confirmation@ == "committed"@)
    &&& (entries[start + 1] matches TerminalMetricRegistration::Publication(actual, confirmation)
        && actual == outcome && confirmation@ == "reconciled"@)
    &&& entries[start + 2] == TerminalMetricRegistration::MissingTimestamp(outcome)
    &&& entries[start + 3] == TerminalMetricRegistration::ObservationToCommit(outcome)
}

pub open spec fn terminal_metric_registrations_result(plan: [TerminalMetricRegistration; 13]) -> bool {
    &&& terminal_outcome_registrations(plan@, 0, TerminalOutcome::Completed)
    &&& terminal_outcome_registrations(plan@, 4, TerminalOutcome::Failed)
    &&& terminal_outcome_registrations(plan@, 8, TerminalOutcome::Cancelled)
    &&& plan@[12] is InvalidTimestamp
}

pub open spec fn terminal_clock_covers_result(observed_bits: u64, committed_bits: u64, result: bool) -> bool {
    let positive_infinity = 0x7ff0_0000_0000_0000u64;
    let ordered = committed_bits <= positive_infinity || committed_bits == 0x8000_0000_0000_0000u64;
    let committed_magnitude = if committed_bits == 0x8000_0000_0000_0000u64 { 0 } else { committed_bits };
    result <==> (observed_bits < positive_infinity && ordered && committed_magnitude >= observed_bits)
}

pub open spec fn admission_write_family_result(event: AdmissionWriteEvent, active_turn: Option<u64>, result: Option<&str>) -> bool {
    let idle_usage = event is Usage && active_turn is None;
    let ready = event matches AdmissionWriteEvent::StatusChanged { from, to }
        && (from is Starting || from is Restarting) && to is Ready;
    &&& (result is None <==> (event is Other || event is Usage && !idle_usage || event is StatusChanged && !ready))
    &&& (result matches Some(label) ==> {
        &&& (label@ == "runtime_metadata"@ <==> event is RuntimeMetadataChanged)
        &&& (label@ == "runtime_mode"@ <==> event is ModeChanged)
        &&& (label@ == "runtime_configuration"@ <==> event is ConfigOptionsSet)
        &&& (label@ == "runtime_commands"@ <==> event is AvailableCommandsSet)
        &&& (label@ == "idle_usage"@ <==> idle_usage)
        &&& (label@ == "managed_context"@ <==> event is RefreshContextDelivery)
        &&& (label@ == "settings"@ <==> event is UpdateSettingsDelivery)
        &&& (label@ == "first_message"@ <==> event is FirstMessageChanged)
        &&& (label@ == "turn_started"@ <==> event is TurnStarted)
        &&& (label@ == "publish_ready"@ <==> ready)
        &&& (label@ == "publish_connection"@ <==> event is ConversationOpened)
    })
}

pub open spec fn admission_setup_writer_result(writer: &str, result: bool) -> bool {
    result <==> writer@ == "onboarding_setup"@
}

pub open spec fn admission_setup_origin_result(active_turn: Option<u64>, sequence: u64, origin: &[u8], result: bool) -> bool {
    result <==> (
        active_turn == Some(sequence)
        && origin@.len() >= 8
        && origin@.take(8) == (b"command:")@
    )
}

}
