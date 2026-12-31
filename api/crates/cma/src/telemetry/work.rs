//! Process observations after confirmed persistence, never a durable SLI ledger.
use cma_operation_runner::work_telemetry::{
    admission_write_family, initialize_terminal_metrics, record_terminal_publication,
    AdmissionMetrics, AdmissionOutcome, AdmissionWriteEvent, TerminalOutcome,
};
use cma_operation_runner::writer::committed_revision_follows;
use layer2_core::sandbox::agent_io::{CommandLedgerError, CommandReservationResult};
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogKind, AgentOperationKind};
use sha2::{Digest, Sha256};

pub(crate) fn initialize() {
    lifecycle::initialize();
    initialize_terminal_metrics();
}

// Producers bind these contracts when the lifecycle transaction and shard workers land.
#[allow(dead_code)]
pub(crate) mod lifecycle {
    use cma_am_mongo_primitives::guarded::{
        GuardedWriteError, PreemptionOutcome, TransitionOutcome,
    };
    use cma_operation_runner::work_telemetry::CasOutcome;
    pub(crate) use cma_operation_runner::work_telemetry::{record_cas, CasWorker};
    pub(crate) use cma_operation_runner::work_telemetry::{
        Transaction, TransactionOutcome, TransactionPhase,
    };
    pub(crate) use layer2_core::sandbox::lifecycle::MajorOpKind;

    pub(super) fn initialize() {
        cma_operation_runner::work_telemetry::describe_lifecycle_metrics();
    }

    pub(crate) trait GuardedCasOutcome {
        fn cas_outcome(self) -> CasOutcome;
    }

    impl GuardedCasOutcome for TransitionOutcome {
        // formal: no decision — Project the guarded transition tag to the corresponding metric tag.
        fn cas_outcome(self) -> CasOutcome {
            match self {
                Self::Applied => CasOutcome::Applied,
                Self::StaleFence => CasOutcome::StaleFence,
                Self::Superseded => CasOutcome::Superseded,
            }
        }
    }

    impl GuardedCasOutcome for PreemptionOutcome {
        // formal: no decision — Project the guarded preemption tag without the diagnostic-only fence.
        fn cas_outcome(self) -> CasOutcome {
            match self {
                Self::Applied { .. } => CasOutcome::Applied,
                Self::StaleFence => CasOutcome::StaleFence,
                Self::Superseded => CasOutcome::Superseded,
            }
        }
    }

    // formal: core — Forward the guarded result tag or the exact failing Mongo driver reply. | work_telemetry::CasOutcome::from_mongo
    pub(crate) fn guarded_cas_outcome<T: Copy + GuardedCasOutcome>(
        result: &Result<T, GuardedWriteError>,
    ) -> CasOutcome {
        match result {
            Ok(outcome) => outcome.cas_outcome(),
            Err(GuardedWriteError::Mongo(error)) => CasOutcome::from_mongo(error),
            Err(GuardedWriteError::Invalid(_)) => CasOutcome::Other,
        }
    }
}

pub(crate) struct Admission(AdmissionMetrics);

impl Admission {
    // formal: no decision — Construct the work telemetry recorder for the supplied operation.
    pub(crate) fn new(operation: &'static str) -> Self {
        Self(AdmissionMetrics::new(operation))
    }

    // formal: no decision — Project the command ledger result for the metric recorder.
    pub(crate) fn result<T>(&mut self, result: &Result<T, CommandLedgerError>) {
        match result {
            Ok(_) => self.0.observe(AdmissionOutcome::Confirmed),
            Err(error) => self.record_error(error),
        }
    }

    // formal: no decision — Forward the reservation tag or the original command ledger error.
    pub(crate) fn reservation(
        &mut self,
        result: &Result<CommandReservationResult, CommandLedgerError>,
    ) {
        match result {
            Ok(CommandReservationResult::Created(_)) => self.0.observe(AdmissionOutcome::Created),
            Ok(CommandReservationResult::Existing(_)) => self.0.observe(AdmissionOutcome::Existing),
            Err(error) => self.record_error(error),
        }
    }

    // formal: no decision — Project the unavailable variant and preserve the original rejection code.
    fn record_error(&mut self, error: &CommandLedgerError) {
        let outcome = match error {
            CommandLedgerError::Unavailable => AdmissionOutcome::Unconfirmed,
            error => AdmissionOutcome::Rejected(error.code()),
        };
        self.0.observe(outcome);
    }
}

pub(crate) fn published(entries: &[AgentLogEntry], confirmation: &'static str) {
    let now = super::timestamp();
    for entry in entries {
        if let Some(outcome) = terminal(&entry.kind) {
            record_terminal_publication(outcome, &entry.appended_at, confirmation, now);
        }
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
            admission_write_family(
                admission_write_event(&entry.kind),
                agent.conversation.active_turn,
            )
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

// formal: no decision — Project the event's discriminant, including the exact status pair.
fn admission_write_event(kind: &AgentLogKind) -> AdmissionWriteEvent {
    use AgentLogKind as K;
    match kind {
        K::RuntimeMetadataChanged { .. } => AdmissionWriteEvent::RuntimeMetadataChanged,
        K::ModeChanged { .. } => AdmissionWriteEvent::ModeChanged,
        K::ConfigOptionsSet { .. } => AdmissionWriteEvent::ConfigOptionsSet,
        K::AvailableCommandsSet { .. } => AdmissionWriteEvent::AvailableCommandsSet,
        K::UsageUpdated { .. } | K::Usage { .. } => AdmissionWriteEvent::Usage,
        K::OperationDeliveryChanged {
            operation: AgentOperationKind::RefreshContext,
            ..
        } => AdmissionWriteEvent::RefreshContextDelivery,
        K::OperationDeliveryChanged {
            operation: AgentOperationKind::UpdateSettings,
            ..
        } => AdmissionWriteEvent::UpdateSettingsDelivery,
        K::FirstMessageChanged { .. } => AdmissionWriteEvent::FirstMessageChanged,
        K::TurnStarted { .. } => AdmissionWriteEvent::TurnStarted,
        K::StatusChanged { from, to } => AdmissionWriteEvent::StatusChanged {
            from: *from,
            to: *to,
        },
        K::ConversationOpened { .. } => AdmissionWriteEvent::ConversationOpened,
        _ => AdmissionWriteEvent::Other,
    }
}
// formal: no decision — Project the terminal log tags for the publication recorder.
fn terminal(kind: &AgentLogKind) -> Option<TerminalOutcome> {
    match kind {
        AgentLogKind::TurnCompleted { .. } => Some(TerminalOutcome::Completed),
        AgentLogKind::TurnFailed { .. } => Some(TerminalOutcome::Failed),
        AgentLogKind::TurnInterrupted { .. } => Some(TerminalOutcome::Cancelled),
        _ => None,
    }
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
            guarded_cas_outcome, record_cas, CasWorker, MajorOpKind, Transaction,
            TransactionOutcome, TransactionPhase,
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
            let err = |e| guarded_cas_outcome::<TransitionOutcome>(&Err(e));
            let mongo = |k: ErrorKind| err(GuardedWriteError::Mongo(Error::from(k)));
            rec(guarded_cas_outcome(&Ok(TransitionOutcome::Applied)));
            rec(guarded_cas_outcome(&Ok(TransitionOutcome::StaleFence)));
            rec(guarded_cas_outcome(&Ok(PreemptionOutcome::Superseded)));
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
        let f =
            |kind, active_turn| admission_write_family(admission_write_event(kind), active_turn);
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
        assert_eq!(f(&meta, None), Some("runtime_metadata"));
        assert_eq!(f(&ctx, None), Some("managed_context"));
        assert_eq!(f(&delta, Some(42)), None);
    }

    #[test]
    fn only_real_terminal_kinds_and_valid_clock_order_produce_samples() {
        use cma_operation_runner::work_telemetry::terminal_observed_delay as d;
        use AgentLogKind::{AgentMessage, TurnCompleted, TurnInterrupted};
        assert!(matches!(
            terminal(&TurnCompleted { turn_sequence: 1 }),
            Some(TerminalOutcome::Completed)
        ));
        assert!(matches!(
            terminal(&TurnInterrupted { turn_sequence: 1 }),
            Some(TerminalOutcome::Cancelled)
        ));
        let msg = AgentMessage {
            content: "private".into(),
        };
        assert!(terminal(&msg).is_none());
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
