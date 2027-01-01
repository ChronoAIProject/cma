//! Closed, content-free outcomes. Successful folds count only after commit.
use super::reconciliation_park::Block;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{AgentResponseStatus, CommandLedgerError};
use std::{cell::Cell, future::Future, time::Duration};

tokio::task_local! {
    // The store owns the attempt number and the scheduler owns the retry warning.
    static TRANSACTION_ATTEMPT: Cell<Option<usize>>;
}

// formal: no decision — Run the work in its own attempt scope and report a failure with the attempt it reached.
pub async fn observe_dispatched(
    id: &AgentCommandId,
    work: impl Future<Output = Result<Duration, CommandLedgerError>>,
) -> Result<Duration, CommandLedgerError> {
    TRANSACTION_ATTEMPT
        .scope(Cell::default(), async {
            let result = work.await;
            if let Err(error) = &result {
                retry_warning(id, error.code(), TRANSACTION_ATTEMPT.with(Cell::get));
            }
            result
        })
        .await
}

// formal: no decision — Record the attempt number the store reports.
pub fn transaction_started(attempt: usize) {
    let _ = TRANSACTION_ATTEMPT.try_with(|current| current.set(Some(attempt)));
}

// formal: no decision — Emit one warning with the supplied code and attempt.
pub fn retry_warning(id: &AgentCommandId, code: &'static str, transaction_attempt: Option<usize>) {
    tracing::warn!(
        target: "cma::commands::scheduler",
        code,
        command_id = %id,
        transaction_attempt,
        "Dispatched command reconciliation failed; scheduling retry"
    );
}

pub enum SettlementConfirmation {
    CommitAcknowledged,
    MajorityReadback,
}

// formal: no decision — Name how the settlement was confirmed and emit one event.
pub fn settled(
    id: &AgentCommandId,
    transaction_attempt: usize,
    status: AgentResponseStatus,
    confirmation: SettlementConfirmation,
) {
    let (confirmation, attempt_outcome) = match confirmation {
        SettlementConfirmation::CommitAcknowledged => ("commit_acknowledged", "committed"),
        SettlementConfirmation::MajorityReadback => ("majority_readback", "commit_unknown"),
    };
    tracing::info!(
        event = "agent_command_reconciliation_settled",
        command_id = %id,
        transaction_attempt,
        confirmation,
        attempt_outcome,
        status = ?status,
        "Dispatched command reconciliation settled"
    );
}

#[derive(Clone, Copy)]
pub enum Outcome {
    SkippedCurrent,
    Unchanged,
    Advanced,
    Settled,
    UnsupportedEnvelope,
    Blocked(Block),
    Error,
}

impl Outcome {
    // formal: core — Report every outcome under its own name and a block by its permanent park. | metrics | Use the parked result of the recorded reason and copy the other names. | agent_commands::reconciliation_reason::Reason::parked
    fn name(self) -> &'static str {
        match self {
            Self::SkippedCurrent => "skipped_current",
            Self::Unchanged => "unchanged",
            Self::Advanced => "advanced",
            Self::Settled => "settled",
            Self::UnsupportedEnvelope => "unsupported_envelope",
            Self::Blocked(block) if block.reason.parked() => "parked",
            Self::Blocked(_) => "deferred",
            Self::Error => "error",
        }
    }

    // formal: no decision — Count the outcome under its own name.
    pub fn record(self) {
        metrics::counter!("cma_command_reconcile_total", "outcome" => self.name()).increment(1);
    }
}

// formal: no decision — Report a measured zero for every outcome name.
pub fn initialize() {
    for outcome in [
        Outcome::SkippedCurrent,
        Outcome::Unchanged,
        Outcome::Advanced,
        Outcome::Settled,
        Outcome::UnsupportedEnvelope,
        Outcome::Error,
    ] {
        metrics::counter!("cma_command_reconcile_total", "outcome" => outcome.name()).absolute(0);
    }
    for outcome in ["parked", "deferred"] {
        metrics::counter!("cma_command_reconcile_total", "outcome" => outcome).absolute(0);
    }
}

// formal: no decision — Count one failed read of the reconciliation heads.
pub fn heads_failed() {
    metrics::counter!("cma_command_reconcile_heads_errors_total").increment(1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tracing::instrument::WithSubscriber;

    #[derive(Clone, Default)]
    struct Output(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Output {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn conflict_and_settlement_log_the_command_and_actual_attempt() {
        let output = Output::default();
        let writer = output.clone();
        let subscriber = tracing_subscriber::fmt()
            .json()
            .with_writer(move || writer.clone())
            .finish();
        let id = AgentCommandId::generate();
        let other = AgentCommandId::generate();
        async {
            let (conflict, early_failure) = tokio::join!(
                observe_dispatched(&id, async {
                    transaction_started(1);
                    tokio::task::yield_now().await;
                    transaction_started(5);
                    Err(CommandLedgerError::Conflict)
                }),
                observe_dispatched(&other, async { Err(CommandLedgerError::Unavailable) }),
            );
            assert!(matches!(conflict, Err(CommandLedgerError::Conflict)));
            assert!(matches!(
                early_failure,
                Err(CommandLedgerError::Unavailable)
            ));
            observe_dispatched(&id, async {
                transaction_started(2);
                settled(
                    &id,
                    2,
                    AgentResponseStatus::Completed,
                    SettlementConfirmation::CommitAcknowledged,
                );
                Ok(Duration::ZERO)
            })
            .await
            .unwrap();
        }
        .with_subscriber(subscriber)
        .await;

        let text = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
        let fields: Vec<_> = text
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["fields"].clone())
            .collect();
        assert_eq!(fields.len(), 3);
        assert_eq!(fields[0]["command_id"], other.as_str());
        assert!(fields[0].get("transaction_attempt").is_none());
        assert_eq!(fields[1]["command_id"], id.as_str());
        assert_eq!(fields[1]["code"], "agent_command_admission_conflict");
        assert_eq!(fields[1]["transaction_attempt"], 5);
        assert_eq!(fields[2]["command_id"], id.as_str());
        assert_eq!(fields[2]["event"], "agent_command_reconciliation_settled");
        assert_eq!(fields[2]["transaction_attempt"], 2);
        assert_eq!(fields[2]["confirmation"], "commit_acknowledged");
        assert_eq!(fields[2]["attempt_outcome"], "committed");
        assert_eq!(fields[2]["status"], "Completed");
    }

    #[test]
    fn outcomes_are_closed_and_head_failures_have_no_resource_labels() {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        metrics::with_local_recorder(&recorder, || {
            initialize();
            for outcome in [
                Outcome::SkippedCurrent,
                Outcome::Unchanged,
                Outcome::Advanced,
                Outcome::Settled,
                Outcome::UnsupportedEnvelope,
                Outcome::Error,
            ] {
                outcome.record();
            }
            heads_failed();
        });
        let rendered = handle.render();
        let lines: Vec<_> = rendered
            .lines()
            .filter(|line| line.starts_with("cma_command_reconcile_total{"))
            .collect();
        assert_eq!(lines.len(), 8);
        for outcome in [
            "skipped_current",
            "unchanged",
            "advanced",
            "settled",
            "unsupported_envelope",
            "error",
        ] {
            assert!(lines.contains(
                &format!("cma_command_reconcile_total{{outcome=\"{outcome}\"}} 1").as_str()
            ));
        }
        assert!(rendered
            .lines()
            .any(|line| line == "cma_command_reconcile_heads_errors_total 1"));
    }
}
