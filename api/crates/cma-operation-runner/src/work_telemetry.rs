//! Process-local observations of operation transactions and conditional writes.

use crate::agent_ownership::acquisition_ops::{
    classify_acquisition_cas, statement_observation, AcquisitionCasOutcome,
};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::AgentStatus;
use cma_types::seconds_from_rfc3339;
use mongodb::error::Error;
use sha2::{Digest, Sha256};
use std::time::Instant;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("work_telemetry_spec.rs");

const CAS_ATTEMPTS_TOTAL: &str = "cma_lifecycle_cas_attempts_total";

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CasWorker {
    Sandbox,
    Workspace,
    Agent,
    Outbox,
    Ownership,
    Reconciliation,
}

/// Rule — The conditional-write metric retains the exact worker label.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cas_worker_label_result(worker, result)))]
pub fn cas_worker_label(worker: CasWorker) -> &'static str {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("sandbox");
        reveal_strlit("workspace");
        reveal_strlit("agent");
        reveal_strlit("outbox");
        reveal_strlit("ownership");
        reveal_strlit("reconciliation");
    }
    match worker {
        CasWorker::Sandbox => "sandbox",
        CasWorker::Workspace => "workspace",
        CasWorker::Agent => "agent",
        CasWorker::Outbox => "outbox",
        CasWorker::Ownership => "ownership",
        CasWorker::Reconciliation => "reconciliation",
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CasOutcome {
    Applied,
    WriteConflict,
    StaleFence,
    Superseded,
    Unknown,
    Other,
}

/// Rule — The conditional-write metric retains the exact outcome label.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cas_outcome_label_result(outcome, result)))]
pub fn cas_outcome_label(outcome: CasOutcome) -> &'static str {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("applied");
        reveal_strlit("write_conflict");
        reveal_strlit("stale_fence");
        reveal_strlit("superseded");
        reveal_strlit("unknown");
        reveal_strlit("other");
    }
    match outcome {
        CasOutcome::Applied => "applied",
        CasOutcome::WriteConflict => "write_conflict",
        CasOutcome::StaleFence => "stale_fence",
        CasOutcome::Superseded => "superseded",
        CasOutcome::Unknown => "unknown",
        CasOutcome::Other => "other",
    }
}

impl CasOutcome {
    // formal: core — Classify the exact driver statement observation with the shared CAS rule. | agent_ownership::acquisition_ops::classify_acquisition_cas
    pub fn from_mongo(error: &Error) -> Self {
        cas_acquisition_outcome(classify_acquisition_cas(statement_observation(error)))
    }
}

/// Rule — A conditional-write metric keeps the exact acquisition outcome tag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cas_acquisition_outcome_result(outcome, result)))]
pub fn cas_acquisition_outcome(outcome: AcquisitionCasOutcome) -> CasOutcome {
    match outcome {
        AcquisitionCasOutcome::Applied => CasOutcome::Applied,
        AcquisitionCasOutcome::StaleFence => CasOutcome::StaleFence,
        AcquisitionCasOutcome::WriteConflict => CasOutcome::WriteConflict,
        AcquisitionCasOutcome::Unknown => CasOutcome::Unknown,
        AcquisitionCasOutcome::Other => CasOutcome::Other,
    }
}

// formal: no decision — Describe the conditional-write counter on the existing metric route.
pub fn describe_cas_counter() {
    metrics::describe_counter!(
        CAS_ATTEMPTS_TOTAL,
        "Actual conditional write attempts by worker and outcome"
    );
}

/// Count once at the actual conditional write boundary, including each issued retry.
// formal: core — Increment once using the checked worker and outcome labels. | work_telemetry::cas_worker_label
pub fn record_cas(worker: CasWorker, outcome: CasOutcome) {
    let worker = cas_worker_label(worker);
    let outcome = cas_outcome_label(outcome);
    metrics::counter!(CAS_ATTEMPTS_TOTAL, "worker" => worker, "outcome" => outcome).increment(1);
}

const TRANSACTION_SECONDS: &str = "cma_lifecycle_transaction_seconds";
const EXTERNAL_IO_TOTAL: &str = "cma_lifecycle_transaction_external_io_total";

// formal: no decision — Describe the three fixed lifecycle metrics in their original order.
pub fn describe_lifecycle_metrics() {
    metrics::describe_histogram!(
        TRANSACTION_SECONDS,
        "Duration of lifecycle transactions by confirmed outcome"
    );
    metrics::describe_counter!(
        EXTERNAL_IO_TOTAL,
        "External calls attempted while a lifecycle transaction was open"
    );
    describe_cas_counter();
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TransactionPhase {
    Admission,
    Commit,
    Rollback,
}
/// Rule — The transaction phase keeps its one-letter metric label.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transaction_phase_label_result(phase, result)))]
pub fn transaction_phase_label(phase: TransactionPhase) -> &'static str {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("a");
        reveal_strlit("c");
        reveal_strlit("r");
    }
    match phase {
        TransactionPhase::Admission => "a",
        TransactionPhase::Commit => "c",
        TransactionPhase::Rollback => "r",
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TransactionOutcome {
    Committed,
    ConfirmedByReadback,
    Refused,
    Aborted,
    Unconfirmed,
}

/// Rule — The transaction records its exact final outcome, treating a dropped unfinished transaction as cancelled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transaction_outcome_label_result(outcome, result)))]
pub fn transaction_outcome_label(outcome: Option<TransactionOutcome>) -> &'static str {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("cancelled");
        reveal_strlit("committed");
        reveal_strlit("reconciled");
        reveal_strlit("refused");
        reveal_strlit("aborted");
        reveal_strlit("unconfirmed");
    }
    match outcome {
        None => "cancelled",
        Some(TransactionOutcome::Committed) => "committed",
        Some(TransactionOutcome::ConfirmedByReadback) => "reconciled",
        Some(TransactionOutcome::Refused) => "refused",
        Some(TransactionOutcome::Aborted) => "aborted",
        Some(TransactionOutcome::Unconfirmed) => "unconfirmed",
    }
}

/// Rule — Count the attempted I/O once, saturating at the largest representable count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transaction_external_call_count_result(count, result)))]
pub fn transaction_external_call_count(count: u64) -> u64 {
    count.saturating_add(1)
}

#[must_use = "keep the recorder alive through transaction completion or cancellation"]
pub struct Transaction {
    operation: &'static str,
    phase: &'static str,
    started: Instant,
    outcome: Option<TransactionOutcome>,
    external_calls: u64,
}
impl Transaction {
    // formal: core — Initialize with the checked operation and phase labels, then sample the clock once. | work_telemetry::operation_label
    pub fn begin(operation: MajorOpKind, phase: TransactionPhase) -> Self {
        Self {
            operation: operation_label(operation),
            phase: transaction_phase_label(phase),
            started: Instant::now(),
            outcome: None,
            external_calls: 0,
        }
    }

    /// Record at an external call's dispatch boundary, while the session is in a transaction.
    // formal: core — Count one attempted I/O using the checked saturating increment. | work_telemetry::transaction_external_call_count
    pub fn external_io_attempted(&mut self) {
        self.external_calls = transaction_external_call_count(self.external_calls);
    }

    /// Resolve after commit or authoritative readback. Report uncertainty until it is resolved.
    // formal: no decision — Store the supplied transaction outcome before the recorder drops.
    pub fn finish(mut self, outcome: TransactionOutcome) {
        self.outcome = Some(outcome);
    }
}
impl Drop for Transaction {
    // formal: core — Record the checked outcome and elapsed time, then count the actual external calls. | work_telemetry::transaction_outcome_label
    fn drop(&mut self) {
        let outcome = transaction_outcome_label(self.outcome);
        metrics::histogram!(TRANSACTION_SECONDS, "operation" => self.operation, "phase" => self.phase, "outcome" => outcome)
            .record(self.started.elapsed().as_secs_f64());
        metrics::counter!(EXTERNAL_IO_TOTAL, "operation" => self.operation, "phase" => self.phase)
            .increment(self.external_calls);
    }
}

/// Rule — The transaction names the exact operation kind in snake case.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_label_result(operation, result)))]
pub fn operation_label(operation: MajorOpKind) -> &'static str {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("claim_prepared_sandbox");
        reveal_strlit("provision_sandbox");
        reveal_strlit("create_workspace");
        reveal_strlit("remove_workspace");
        reveal_strlit("start_agent");
        reveal_strlit("turn");
        reveal_strlit("stop_agent");
        reveal_strlit("restart_agent");
        reveal_strlit("delete_agent");
        reveal_strlit("pause_sandbox");
        reveal_strlit("revive_sandbox");
        reveal_strlit("update_sandbox_image");
        reveal_strlit("retire_sandbox");
    }
    match operation {
        MajorOpKind::ClaimPreparedSandbox => "claim_prepared_sandbox",
        MajorOpKind::ProvisionSandbox => "provision_sandbox",
        MajorOpKind::CreateWorkspace => "create_workspace",
        MajorOpKind::RemoveWorkspace => "remove_workspace",
        MajorOpKind::StartAgent => "start_agent",
        MajorOpKind::Turn => "turn",
        MajorOpKind::StopAgent => "stop_agent",
        MajorOpKind::RestartAgent => "restart_agent",
        MajorOpKind::DeleteAgent => "delete_agent",
        MajorOpKind::PauseSandbox => "pause_sandbox",
        MajorOpKind::ReviveSandbox => "revive_sandbox",
        MajorOpKind::UpdateSandboxImage => "update_sandbox_image",
        MajorOpKind::RetireSandbox => "retire_sandbox",
    }
}

/// The observation supplied by the command ledger or admission lifetime.
#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AdmissionOutcome {
    Cancelled,
    Confirmed,
    Created,
    Existing,
    Unconfirmed,
    Rejected(&'static str),
}

/// Rule — Keep each admission label and report the exact rejection code when supplied.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_outcome_label_result(outcome, result)))]
pub fn admission_outcome_label(outcome: AdmissionOutcome) -> &'static str {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("cancelled");
        reveal_strlit("confirmed");
        reveal_strlit("created");
        reveal_strlit("existing");
        reveal_strlit("unconfirmed");
    }
    match outcome {
        AdmissionOutcome::Cancelled => "cancelled",
        AdmissionOutcome::Confirmed => "confirmed",
        AdmissionOutcome::Created => "created",
        AdmissionOutcome::Existing => "existing",
        AdmissionOutcome::Unconfirmed => "unconfirmed",
        AdmissionOutcome::Rejected(code) => code,
    }
}

pub struct AdmissionMetrics {
    operation: &'static str,
    started: Instant,
    outcome: AdmissionOutcome,
}

impl AdmissionMetrics {
    // formal: no decision — Sample the clock once and initialize the unfinished admission.
    pub fn new(operation: &'static str) -> Self {
        Self {
            operation,
            started: Instant::now(),
            outcome: AdmissionOutcome::Cancelled,
        }
    }

    // formal: no decision — Replace the metric observation with the supplied result.
    pub fn observe(&mut self, outcome: AdmissionOutcome) {
        self.outcome = outcome;
    }
}

impl Drop for AdmissionMetrics {
    // formal: core — Record the checked admission label, then sample the elapsed time. | work_telemetry::admission_outcome_label
    fn drop(&mut self) {
        let outcome = admission_outcome_label(self.outcome);
        metrics::counter!("cma_admission_attempts_total", "operation" => self.operation, "outcome" => outcome).increment(1);
        metrics::histogram!("cma_admission_seconds", "operation" => self.operation, "outcome" => outcome).record(self.started.elapsed().as_secs_f64());
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TerminalOutcome {
    Completed,
    Failed,
    Cancelled,
}

/// Rule — The terminal metric retains the exact publication outcome label.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_outcome_label_result(outcome, result)))]
pub fn terminal_outcome_label(outcome: TerminalOutcome) -> &'static str {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("completed");
        reveal_strlit("failed");
        reveal_strlit("cancelled");
    }
    match outcome {
        TerminalOutcome::Completed => "completed",
        TerminalOutcome::Failed => "failed",
        TerminalOutcome::Cancelled => "cancelled",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TerminalMetricRegistration {
    Publication(TerminalOutcome, &'static str),
    MissingTimestamp(TerminalOutcome),
    ObservationToCommit(TerminalOutcome),
    InvalidTimestamp,
}

/// Rule — Register both confirmation counters, the missing timestamp counter and the delay histogram for each terminal outcome in order, then the global invalid timestamp counter.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures terminal_metric_registrations_result(plan)))]
pub fn terminal_metric_registrations() -> [TerminalMetricRegistration; 13] {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("committed");
        reveal_strlit("reconciled");
    }
    use TerminalMetricRegistration::{
        InvalidTimestamp, MissingTimestamp, ObservationToCommit, Publication,
    };
    use TerminalOutcome::{Cancelled, Completed, Failed};

    [
        Publication(Completed, "committed"),
        Publication(Completed, "reconciled"),
        MissingTimestamp(Completed),
        ObservationToCommit(Completed),
        Publication(Failed, "committed"),
        Publication(Failed, "reconciled"),
        MissingTimestamp(Failed),
        ObservationToCommit(Failed),
        Publication(Cancelled, "committed"),
        Publication(Cancelled, "reconciled"),
        MissingTimestamp(Cancelled),
        ObservationToCommit(Cancelled),
        InvalidTimestamp,
    ]
}

// formal: core — Register each entry of the checked terminal metrics plan, setting counters to zero. | work_telemetry::terminal_metric_registrations
pub fn initialize_terminal_metrics() {
    use TerminalMetricRegistration as Registration;

    for registration in terminal_metric_registrations() {
        match registration {
            Registration::Publication(outcome, confirmation) => {
                let outcome = terminal_outcome_label(outcome);
                metrics::counter!("cma_terminal_publications_total", "outcome" => outcome, "confirmation" => confirmation).absolute(0);
            }
            Registration::MissingTimestamp(outcome) => {
                let outcome = terminal_outcome_label(outcome);
                metrics::counter!("cma_terminal_native_timestamp_missing_total", "outcome" => outcome)
                    .absolute(0);
            }
            Registration::ObservationToCommit(outcome) => {
                let outcome = terminal_outcome_label(outcome);
                let _ = metrics::histogram!("cma_terminal_observation_to_commit_seconds", "outcome" => outcome);
            }
            Registration::InvalidTimestamp => {
                metrics::counter!("cma_terminal_timestamp_invalid_total").absolute(0);
            }
        }
    }
}

// formal: core — Record each terminal publication and sample only a timestamp in the checked clock window. | work_telemetry::terminal_clock_covers
pub fn record_terminal_publication(
    outcome: TerminalOutcome,
    appended_at: &str,
    confirmation: &'static str,
    committed_at: f64,
) {
    let outcome = terminal_outcome_label(outcome);
    metrics::counter!("cma_terminal_publications_total", "outcome" => outcome, "confirmation" => confirmation).increment(1);
    // appended_at is AM observation/preparation time, not native completion.
    if let Some(delay) = terminal_observed_delay(appended_at, committed_at) {
        metrics::histogram!("cma_terminal_observation_to_commit_seconds", "outcome" => outcome)
            .record(delay);
    } else {
        metrics::counter!("cma_terminal_timestamp_invalid_total").increment(1);
    }
    metrics::counter!("cma_terminal_native_timestamp_missing_total", "outcome" => outcome)
        .increment(1);
}

// formal: core — Parse the stored UTC observation and apply the exact clock ordering before subtracting. | work_telemetry::terminal_clock_covers
pub fn terminal_observed_delay(appended_at: &str, committed_at: f64) -> Option<f64> {
    let observed_at = seconds_from_rfc3339(appended_at)? as f64;
    terminal_clock_covers(observed_at.to_bits(), committed_at.to_bits())
        .then_some(committed_at - observed_at)
}

// IEEE 754 binary64 orders nonnegative, non-NaN values by their unsigned bits.
// Negative zero compares equal to positive zero.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const POSITIVE_INFINITY_BITS: u64 = 0x7ff0_0000_0000_0000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const NEGATIVE_ZERO_BITS: u64 = 0x8000_0000_0000_0000;

/// Rule — The finite nonnegative observation is covered by an ordered committed clock value at or after it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_clock_covers_result(observed_bits, committed_bits, result)))]
pub fn terminal_clock_covers(observed_bits: u64, committed_bits: u64) -> bool {
    observed_bits < POSITIVE_INFINITY_BITS
        && (observed_bits <= committed_bits && committed_bits <= POSITIVE_INFINITY_BITS
            || observed_bits == 0 && committed_bits == NEGATIVE_ZERO_BITS)
}

/// Agent log observations that can contribute to an admission-relevant write trace.
#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AdmissionWriteEvent {
    RuntimeMetadataChanged,
    ModeChanged,
    ConfigOptionsSet,
    AvailableCommandsSet,
    Usage,
    RefreshContextDelivery,
    UpdateSettingsDelivery,
    FirstMessageChanged,
    TurnStarted,
    StatusChanged { from: AgentStatus, to: AgentStatus },
    ConversationOpened,
    Other,
}

/// Rule — Label the event family, with usage only when idle and Ready only from startup or restart.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_write_family_result(event, active_turn, result)))]
pub fn admission_write_family(
    event: AdmissionWriteEvent,
    active_turn: Option<u64>,
) -> Option<&'static str> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("runtime_metadata");
        reveal_strlit("runtime_mode");
        reveal_strlit("runtime_configuration");
        reveal_strlit("runtime_commands");
        reveal_strlit("idle_usage");
        reveal_strlit("managed_context");
        reveal_strlit("settings");
        reveal_strlit("first_message");
        reveal_strlit("turn_started");
        reveal_strlit("publish_ready");
        reveal_strlit("publish_connection");
    }
    Some(match event {
        AdmissionWriteEvent::RuntimeMetadataChanged => "runtime_metadata",
        AdmissionWriteEvent::ModeChanged => "runtime_mode",
        AdmissionWriteEvent::ConfigOptionsSet => "runtime_configuration",
        AdmissionWriteEvent::AvailableCommandsSet => "runtime_commands",
        AdmissionWriteEvent::Usage if active_turn.is_none() => "idle_usage",
        AdmissionWriteEvent::RefreshContextDelivery => "managed_context",
        AdmissionWriteEvent::UpdateSettingsDelivery => "settings",
        AdmissionWriteEvent::FirstMessageChanged => "first_message",
        AdmissionWriteEvent::TurnStarted => "turn_started",
        AdmissionWriteEvent::StatusChanged {
            from: AgentStatus::Starting | AgentStatus::Restarting,
            to: AgentStatus::Ready,
        } => "publish_ready",
        AdmissionWriteEvent::ConversationOpened => "publish_connection",
        _ => return None,
    })
}

/// The Agent and writer fields of one observed commit.
pub struct AdmissionWriterCommit<'a> {
    pub agent: &'a str,
    pub previous_revision: u64,
    pub revision: u64,
    pub last_seq: u64,
    pub active_turn: Option<u64>,
    pub writer: &'static str,
    pub confirmation: &'static str,
}

/// The fields of a TurnStarted event used to identify the original command.
pub struct AdmissionTurnOrigin<'a> {
    pub sequence: u64,
    pub origin: &'a str,
}

/// A projection of an existing log row in commit order.
pub struct AdmissionWriterLog<'a> {
    pub sequence: u64,
    pub event: AdmissionWriteEvent,
    pub turn_origin: Option<AdmissionTurnOrigin<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const COMMAND_ORIGIN_PREFIX: &[u8; 8] = b"command:";

/// Rule — Only the onboarding setup writer inspects command origins for this trace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_setup_writer_result(writer, result)))]
pub fn admission_setup_writer(writer: &str) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_strlit("onboarding_setup"); }
    writer == "onboarding_setup"
}

/// Rule — Only the current turn with the exact command prefix lends the setup origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_setup_origin_result(active_turn, sequence, origin, result)))]
pub fn admission_setup_origin_matches(
    active_turn: Option<u64>,
    sequence: u64,
    origin: &[u8],
) -> bool {
    if !matches!(active_turn, Some(turn) if turn == sequence)
        || origin.len() < COMMAND_ORIGIN_PREFIX.len()
    {
        return false;
    }
    let mut byte = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant byte <= 8,
            origin.len() >= 8,
            forall|i: int| 0 <= i < byte ==> #[trigger] origin@[i] == (b"command:")@[i],
        decreases 8 - byte
    ))]
    while byte < COMMAND_ORIGIN_PREFIX.len() {
        if origin[byte] != COMMAND_ORIGIN_PREFIX[byte] {
            return false;
        }
        byte += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(origin@.take(8) =~= (b"command:")@); }
    true
}

// formal: core — Select the first exact setup origin from the observed log order. | work_telemetry::admission_setup_origin_matches
fn setup_command_hash<'a>(
    commit: &AdmissionWriterCommit<'_>,
    entries: impl Iterator<Item = AdmissionWriterLog<'a>>,
) -> Option<String> {
    for entry in entries {
        let Some(turn) = entry.turn_origin else {
            continue;
        };
        let origin = turn.origin.as_bytes();
        if admission_setup_origin_matches(commit.active_turn, turn.sequence, origin) {
            // The checked prefix consists of eight ASCII bytes, so its end is a UTF-8 boundary.
            return Some(format!(
                "{:x}",
                Sha256::digest(&origin[COMMAND_ORIGIN_PREFIX.len()..])
            ));
        }
    }
    None
}

// formal: core — Require the next committed revision before collecting its admission trace fields. | writer::committed_revision_follows
pub fn record_admission_writer_commit<'a>(
    commit: AdmissionWriterCommit<'_>,
    mut entries: impl Iterator<Item = AdmissionWriterLog<'a>> + Clone,
) {
    if !crate::writer::committed_revision_follows(commit.previous_revision, commit.revision) {
        return;
    }
    let mut families: Vec<_> = entries
        .clone()
        .filter_map(|entry| admission_write_family(entry.event, commit.active_turn))
        .collect();
    families.sort_unstable();
    families.dedup();
    if families.is_empty() {
        return;
    }
    let setup_command_hash = admission_setup_writer(commit.writer)
        .then(|| setup_command_hash(&commit, entries.clone()))
        .flatten();
    tracing::info!(
        target: "cma::agent_manager::writer_publication",
        agent_hash = %format_args!("{:x}", Sha256::digest(commit.agent)),
        previous_agent_revision = commit.previous_revision,
        committed_agent_revision = commit.revision,
        first_log_seq = ?entries.next().map(|entry| entry.sequence),
        committed_last_seq = commit.last_seq,
        active_turn = ?commit.active_turn,
        ?setup_command_hash,
        writer = commit.writer,
        ?families,
        confirmation = commit.confirmation,
        "Agent revision committed by admission-relevant writer"
    );
}
