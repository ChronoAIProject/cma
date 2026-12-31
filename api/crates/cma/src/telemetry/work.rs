//! Process observations after confirmed persistence, never a durable SLI ledger.
use cma_operation_runner::writer::committed_revision_follows;
use layer2_core::sandbox::agent_io::{CommandLedgerError, CommandReservationResult};
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogKind, AgentOperationKind, AgentStatus};
use sha2::{Digest, Sha256};
use std::time::Instant;

pub(crate) fn initialize() {
    lifecycle::initialize();
    for outcome in ["completed", "failed", "cancelled"] {
        for confirmation in ["committed", "reconciled"] {
            metrics::counter!("cma_terminal_publications_total", "outcome" => outcome, "confirmation" => confirmation).absolute(0);
        }
        metrics::counter!("cma_terminal_native_timestamp_missing_total", "outcome" => outcome)
            .absolute(0);
        let _ =
            metrics::histogram!("cma_terminal_observation_to_commit_seconds", "outcome" => outcome);
    }
    metrics::counter!("cma_terminal_timestamp_invalid_total").absolute(0);
}

// Producers bind these contracts when the lifecycle transaction and shard workers land.
#[allow(dead_code)]
pub(crate) mod lifecycle {
    use cma_am_mongo_primitives::guarded::{
        GuardedWriteError, PreemptionOutcome, TransitionOutcome,
    };
    pub(crate) use layer2_core::sandbox::lifecycle::MajorOpKind;
    use std::time::Instant;

    const TRANSACTION_SECONDS: &str = "cma_lifecycle_transaction_seconds";
    const EXTERNAL_IO_TOTAL: &str = "cma_lifecycle_transaction_external_io_total";
    const CAS_ATTEMPTS_TOTAL: &str = "cma_lifecycle_cas_attempts_total";

    pub(super) fn initialize() {
        metrics::describe_histogram!(
            TRANSACTION_SECONDS,
            "Duration of lifecycle transactions by confirmed outcome"
        );
        metrics::describe_counter!(
            EXTERNAL_IO_TOTAL,
            "External calls attempted while a lifecycle transaction was open"
        );
        metrics::describe_counter!(
            CAS_ATTEMPTS_TOTAL,
            "Actual conditional write attempts by worker and outcome"
        );
    }

    #[derive(Clone, Copy)]
    pub(crate) enum TransactionPhase {
        Admission,
        Commit,
        Rollback,
    }
    impl TransactionPhase {
        fn label(self) -> &'static str {
            match self {
                Self::Admission => "a",
                Self::Commit => "c",
                Self::Rollback => "r",
            }
        }
    }

    #[derive(Clone, Copy)]
    pub(crate) enum TransactionOutcome {
        Committed,
        ConfirmedByReadback,
        Refused,
        Aborted,
        Unconfirmed,
    }
    impl TransactionOutcome {
        fn label(self) -> &'static str {
            match self {
                Self::Committed => "committed",
                Self::ConfirmedByReadback => "reconciled",
                Self::Refused => "refused",
                Self::Aborted => "aborted",
                Self::Unconfirmed => "unconfirmed",
            }
        }
    }

    #[must_use = "keep the recorder alive through transaction completion or cancellation"]
    pub(crate) struct Transaction {
        operation: &'static str,
        phase: &'static str,
        started: Instant,
        outcome: Option<TransactionOutcome>,
        external_calls: u64,
    }
    impl Transaction {
        pub(crate) fn begin(operation: MajorOpKind, phase: TransactionPhase) -> Self {
            Self {
                operation: operation_label(operation),
                phase: phase.label(),
                started: Instant::now(),
                outcome: None,
                external_calls: 0,
            }
        }

        /// Record at an external call's dispatch boundary, while the session is in a transaction.
        pub(crate) fn external_io_attempted(&mut self) {
            self.external_calls = self.external_calls.saturating_add(1);
        }

        /// Resolve after commit or authoritative readback. Report uncertainty until it is resolved.
        pub(crate) fn finish(mut self, outcome: TransactionOutcome) {
            self.outcome = Some(outcome);
        }
    }
    impl Drop for Transaction {
        fn drop(&mut self) {
            let outcome = self.outcome.map_or("cancelled", TransactionOutcome::label);
            metrics::histogram!(TRANSACTION_SECONDS, "operation" => self.operation, "phase" => self.phase, "outcome" => outcome)
                .record(self.started.elapsed().as_secs_f64());
            metrics::counter!(EXTERNAL_IO_TOTAL, "operation" => self.operation, "phase" => self.phase)
                .increment(self.external_calls);
        }
    }

    fn operation_label(operation: MajorOpKind) -> &'static str {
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

    #[derive(Clone, Copy)]
    pub(crate) enum CasWorker {
        Sandbox,
        Workspace,
        Agent,
        Outbox,
        Ownership,
        Reconciliation,
    }
    impl CasWorker {
        fn label(self) -> &'static str {
            match self {
                Self::Sandbox => "sandbox",
                Self::Workspace => "workspace",
                Self::Agent => "agent",
                Self::Outbox => "outbox",
                Self::Ownership => "ownership",
                Self::Reconciliation => "reconciliation",
            }
        }
    }

    #[derive(Clone, Copy)]
    pub(crate) enum CasOutcome {
        Applied,
        WriteConflict,
        StaleFence,
        Superseded,
        Unknown,
        Other,
    }
    impl CasOutcome {
        fn label(self) -> &'static str {
            match self {
                Self::Applied => "applied",
                Self::WriteConflict => "write_conflict",
                Self::StaleFence => "stale_fence",
                Self::Superseded => "superseded",
                Self::Unknown => "unknown",
                Self::Other => "other",
            }
        }
        pub(crate) fn from_guarded<T: Copy + Into<Self>>(
            result: &Result<T, GuardedWriteError>,
        ) -> Self {
            use mongodb::error::{ErrorKind as K, WriteFailure as W};
            match result {
                Ok(outcome) => (*outcome).into(),
                Err(GuardedWriteError::Mongo(error)) => match error.kind.as_ref() {
                    K::Command(f) if f.code == 112 => Self::WriteConflict,
                    K::Write(W::WriteError(f)) if f.code == 112 => Self::WriteConflict,
                    K::Io(_) | K::Write(W::WriteConcernError(_)) => Self::Unknown,
                    _ => Self::Other,
                },
                Err(GuardedWriteError::Invalid(_)) => Self::Other,
            }
        }
    }
    impl From<TransitionOutcome> for CasOutcome {
        fn from(outcome: TransitionOutcome) -> Self {
            match outcome {
                TransitionOutcome::Applied => Self::Applied,
                TransitionOutcome::StaleFence => Self::StaleFence,
                TransitionOutcome::Superseded => Self::Superseded,
            }
        }
    }
    impl From<PreemptionOutcome> for CasOutcome {
        fn from(outcome: PreemptionOutcome) -> Self {
            match outcome {
                PreemptionOutcome::Applied { .. } => Self::Applied,
                PreemptionOutcome::StaleFence => Self::StaleFence,
                PreemptionOutcome::Superseded => Self::Superseded,
            }
        }
    }

    /// Count once at the actual conditional write boundary, including each issued retry.
    pub(crate) fn record_cas(worker: CasWorker, outcome: CasOutcome) {
        metrics::counter!(CAS_ATTEMPTS_TOTAL, "worker" => worker.label(), "outcome" => outcome.label())
            .increment(1);
    }
}

pub(crate) struct Admission {
    operation: &'static str,
    started: Instant,
    outcome: &'static str,
}
impl Admission {
    pub(crate) fn new(operation: &'static str) -> Self {
        Self {
            operation,
            started: Instant::now(),
            outcome: "cancelled",
        }
    }
    pub(crate) fn result<T>(&mut self, result: &Result<T, CommandLedgerError>) {
        self.outcome = match result {
            Ok(_) => "confirmed",
            Err(CommandLedgerError::Unavailable) => "unconfirmed",
            Err(error) => error.code(),
        };
    }
    pub(crate) fn reservation(
        &mut self,
        result: &Result<CommandReservationResult, CommandLedgerError>,
    ) {
        self.result(result);
        match result {
            Ok(CommandReservationResult::Created(_)) => self.outcome = "created",
            Ok(CommandReservationResult::Existing(_)) => self.outcome = "existing",
            Err(_) => {}
        }
    }
}
impl Drop for Admission {
    fn drop(&mut self) {
        metrics::counter!("cma_admission_attempts_total", "operation" => self.operation, "outcome" => self.outcome).increment(1);
        metrics::histogram!("cma_admission_seconds", "operation" => self.operation, "outcome" => self.outcome).record(self.started.elapsed().as_secs_f64());
    }
}

pub(crate) fn published(entries: &[AgentLogEntry], confirmation: &'static str) {
    let now = super::timestamp();
    for entry in entries {
        let Some(outcome) = terminal(&entry.kind) else {
            continue;
        };
        metrics::counter!("cma_terminal_publications_total", "outcome" => outcome, "confirmation" => confirmation).increment(1);
        // appended_at is AM observation/preparation time, NOT native completion.
        if let Some(delay) = observed_delay(&entry.appended_at, now) {
            metrics::histogram!("cma_terminal_observation_to_commit_seconds", "outcome" => outcome)
                .record(delay);
        } else {
            metrics::counter!("cma_terminal_timestamp_invalid_total").increment(1);
        }
        metrics::counter!("cma_terminal_native_timestamp_missing_total", "outcome" => outcome)
            .increment(1);
    }
}

pub(crate) fn admission_writer_committed(
    agent: &Agent,
    previous_revision: u64,
    entries: &[AgentLogEntry],
    writer: &'static str,
    confirmation: &'static str,
) {
    if !committed_revision_follows(previous_revision, agent.revision) {
        return;
    }
    let mut families: Vec<_> = entries
        .iter()
        .filter_map(|entry| {
            admission_write_family(&entry.kind, agent.conversation.active_turn.is_none())
        })
        .collect();
    families.sort_unstable();
    families.dedup();
    if families.is_empty() {
        return;
    }
    let setup_command_hash = (writer == "onboarding_setup")
        .then(|| {
            entries.iter().find_map(|entry| match &entry.kind {
                AgentLogKind::TurnStarted {
                    turn_sequence,
                    origin_key: Some(origin),
                    ..
                } if Some(*turn_sequence) == agent.conversation.active_turn => {
                    origin.strip_prefix("command:")
                }
                _ => None,
            })
        })
        .flatten()
        .map(|command| format!("{:x}", Sha256::digest(command)));
    tracing::info!(
        target: "cma::agent_manager::writer_publication",
        agent_hash = %format_args!("{:x}", Sha256::digest(agent.id.as_str())),
        previous_agent_revision = previous_revision,
        committed_agent_revision = agent.revision,
        first_log_seq = ?entries.first().map(|entry| entry.seq),
        committed_last_seq = agent.conversation.last_seq,
        active_turn = ?agent.conversation.active_turn,
        ?setup_command_hash,
        writer,
        ?families,
        confirmation,
        "Agent revision committed by admission-relevant writer"
    );
}

fn admission_write_family(kind: &AgentLogKind, idle: bool) -> Option<&'static str> {
    use AgentLogKind as K;
    match kind {
        K::RuntimeMetadataChanged { .. } => Some("runtime_metadata"),
        K::ModeChanged { .. } => Some("runtime_mode"),
        K::ConfigOptionsSet { .. } => Some("runtime_configuration"),
        K::AvailableCommandsSet { .. } => Some("runtime_commands"),
        K::UsageUpdated { .. } | K::Usage { .. } if idle => Some("idle_usage"),
        K::OperationDeliveryChanged {
            operation: AgentOperationKind::RefreshContext,
            ..
        } => Some("managed_context"),
        K::OperationDeliveryChanged {
            operation: AgentOperationKind::UpdateSettings,
            ..
        } => Some("settings"),
        K::FirstMessageChanged { .. } => Some("first_message"),
        K::TurnStarted { .. } => Some("turn_started"),
        K::StatusChanged {
            from: AgentStatus::Starting | AgentStatus::Restarting,
            to: AgentStatus::Ready,
        } => Some("publish_ready"),
        K::ConversationOpened { .. } => Some("publish_connection"),
        _ => None,
    }
}
fn terminal(kind: &AgentLogKind) -> Option<&'static str> {
    match kind {
        AgentLogKind::TurnCompleted { .. } => Some("completed"),
        AgentLogKind::TurnFailed { .. } => Some("failed"),
        AgentLogKind::TurnInterrupted { .. } => Some("cancelled"),
        _ => None,
    }
}
fn observed_delay(at: &str, now: f64) -> Option<f64> {
    let at = layer2_core::seconds_from_rfc3339(at)? as f64;
    (now >= at).then_some(now - at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_recorders_preserve_transaction_and_conditional_write_outcomes() {
        use cma_am_mongo_primitives::guarded::{
            GuardedWriteError, PreemptionOutcome, TransitionOutcome,
        };
        use lifecycle::{
            record_cas, CasOutcome, CasWorker, MajorOpKind, Transaction, TransactionOutcome,
            TransactionPhase,
        };
        use mongodb::bson::{deserialize_from_document, doc};
        use mongodb::error::{CommandError, Error, ErrorKind, WriteConcernError, WriteFailure};

        let conflict: CommandError = deserialize_from_document(
            doc! {"code": 112, "codeName": "WriteConflict", "errmsg": "conflict"},
        )
        .unwrap();
        let concern: WriteConcernError = deserialize_from_document(
            doc! {"code": 64, "codeName": "Synthetic", "errmsg": "concern", "errorLabels": []},
        )
        .unwrap();
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        metrics::with_local_recorder(&recorder, || {
            let begin =
                || Transaction::begin(MajorOpKind::RetireSandbox, TransactionPhase::Admission);
            let mut confirmed = begin();
            confirmed.external_io_attempted();
            confirmed.finish(TransactionOutcome::ConfirmedByReadback);
            begin().finish(TransactionOutcome::Refused);
            begin().finish(TransactionOutcome::Unconfirmed);
            drop(begin());

            let rec = |o| record_cas(CasWorker::Sandbox, o);
            let err = |e| CasOutcome::from_guarded::<TransitionOutcome>(&Err(e));
            let mongo = |k: ErrorKind| err(GuardedWriteError::Mongo(Error::from(k)));
            rec(CasOutcome::from_guarded(&Ok(TransitionOutcome::Applied)));
            rec(TransitionOutcome::StaleFence.into());
            rec(PreemptionOutcome::Superseded.into());
            rec(mongo(ErrorKind::Command(conflict)));
            rec(mongo(ErrorKind::Write(WriteFailure::WriteConcernError(
                concern,
            ))));
            rec(err(GuardedWriteError::Invalid("bad".into())));
        });

        let rendered = handle.render();
        let has = |prefix: &str, needles: &[&str]| {
            rendered.lines().any(|l| {
                l.starts_with(prefix) && needles.iter().all(|n| l.contains(n)) && l.ends_with("} 1")
            })
        };
        let tx = "cma_lifecycle_transaction_seconds_count{";
        for o in ["reconciled", "refused", "unconfirmed", "cancelled"] {
            let l = format!("outcome=\"{o}\"");
            assert!(has(
                tx,
                &["operation=\"retire_sandbox\"", "phase=\"a\"", &l]
            ));
        }
        assert!(!rendered.contains("outcome=\"committed\""));
        assert!(has("cma_lifecycle_transaction_external_io_total{", &[]));
        let cas = "cma_lifecycle_cas_attempts_total{";
        for o in "applied stale_fence superseded write_conflict unknown other".split_whitespace() {
            let l = format!("outcome=\"{o}\"");
            assert!(has(cas, &["worker=\"sandbox\"", &l]));
        }
    }

    #[test]
    fn admission_write_families_use_typed_events_and_skip_text() {
        use layer2_core::sandbox::{AgentOperationDelivery, AgentRuntimeMetadata};
        use AgentLogKind::{AgentMessageDelta, OperationDeliveryChanged, RuntimeMetadataChanged};
        let f = admission_write_family;
        let meta = RuntimeMetadataChanged {
            metadata: AgentRuntimeMetadata::default(),
        };
        let ctx = OperationDeliveryChanged {
            operation_sequence: 1,
            operation: AgentOperationKind::RefreshContext,
            state: AgentOperationDelivery::DispatchFenced,
        };
        let delta = AgentMessageDelta {
            offset: 0,
            content: "example text".into(),
        };
        assert_eq!(f(&meta, true), Some("runtime_metadata"));
        assert_eq!(f(&ctx, true), Some("managed_context"));
        assert_eq!(f(&delta, false), None);
    }

    #[test]
    fn only_real_terminal_kinds_and_valid_clock_order_produce_samples() {
        use AgentLogKind::{AgentMessage, TurnCompleted, TurnInterrupted};
        let (t, d) = (terminal, observed_delay);
        assert_eq!(t(&TurnCompleted { turn_sequence: 1 }), Some("completed"));
        assert_eq!(t(&TurnInterrupted { turn_sequence: 1 }), Some("cancelled"));
        let msg = AgentMessage {
            content: "private".into(),
        };
        assert_eq!(t(&msg), None);
        assert_eq!(d("2026-11-11T00:00:00Z", 1794355205.), Some(5.));
        assert_eq!(d("2026-11-11T00:00:00Z", 0.), None);
        assert_eq!(d("invalid", 1794355205.), None);
    }
    #[test]
    fn cancellation_and_unconfirmed_results_are_never_accepted_counts() {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        metrics::with_local_recorder(&recorder, || {
            {
                let _cancelled = Admission::new("reserve_command");
            }
            let mut unconfirmed = Admission::new("reserve_command");
            unconfirmed.result::<()>(&Err(CommandLedgerError::Unavailable));
        });
        let text = handle.render();
        assert!(text.contains("outcome=\"cancelled\""));
        assert!(text.contains("outcome=\"unconfirmed\""));
        assert!(!text.contains("outcome=\"created\""));
    }
}
