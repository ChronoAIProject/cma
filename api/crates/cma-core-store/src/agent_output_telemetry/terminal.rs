//! Opt-in observations of the commit that ends a turn.

use layer2_core::sandbox::{AgentConversationError, AgentLogEntry, AgentUpdateOutcome};
use layer3_adapter::{
    terminal_observation::{self, Correlation, Details, Observer, Outcome, Stage, WaitMode},
    ConversationUpdate,
};
use std::{cell::Cell, future::Future};
use tokio::time::Instant;

use super::refusal;
use super::rules::{
    closing_entry, first_known, observed_update, published_confirmation, record_retry,
    refusal_outcome, retry_outcome, terminal_outcome, RetryRecord, TerminalOutcomes,
};
use crate::agent_log_codec::log_event;

tokio::task_local! { static COMMIT: Cell<Commit>; }

const OUTCOMES: TerminalOutcomes<Outcome> = TerminalOutcomes {
    recorded: Outcome::Ok,
    unknown_commit: Outcome::UnknownCommit,
    unavailable: Outcome::Unavailable,
    owner_changed: Outcome::OwnerChanged,
    target_changed: Outcome::TargetChanged,
    aborted: Outcome::Aborted,
};

#[derive(Clone, Copy, Default)]
struct Commit {
    started: Option<Instant>,
    confirmed: Option<Instant>,
    retries: RetryRecord,
    last_retry: Option<Outcome>,
}

impl Commit {
    // formal: core — Count the retry and keep the outcome that caused it. | agent_output_telemetry::rules::record_retry
    fn retry(&mut self, outcome: Outcome) {
        self.retries = record_retry(self.retries, matches!(outcome, Outcome::UnknownCommit));
        self.last_retry = Some(outcome);
    }
}

// formal: core — Keep the first start of the observed commit. | agent_output_telemetry::rules::first_known
pub fn commit_started() {
    let Ok(mut stats) = COMMIT.try_with(Cell::get) else {
        return;
    };
    stats.started = first_known(stats.started, Some(Instant::now()));
    COMMIT.with(|scope| scope.set(stats));
}

// formal: no decision — Add one retry to the observed commit, if any.
pub fn commit_retry(outcome: Outcome) {
    let _ = COMMIT.try_with(|scope| {
        let mut stats = scope.get();
        stats.retry(outcome);
        scope.set(stats);
    });
}

// formal: no decision — Report whether the caller runs inside an observed commit.
pub fn commit_is_observed() -> bool {
    COMMIT.try_with(|_| ()).is_ok()
}

// formal: core — Take the latest confirmation time and keep the earlier one when none is given. | agent_output_telemetry::rules::first_known
pub fn commit_confirmed(at: Option<Instant>) {
    let Ok(mut stats) = COMMIT.try_with(Cell::get) else {
        return;
    };
    stats.confirmed = first_known(at, stats.confirmed);
    COMMIT.with(|scope| scope.set(stats));
}

pub struct TerminalObservation {
    observer: &'static Observer,
    correlation: Correlation,
    commit: Commit,
}

impl TerminalObservation {
    // formal: core — Identify the update only for an active observer and record its arrival. | agent_output_telemetry::rules::observed_update
    pub fn dequeue(update: &ConversationUpdate) -> Option<Self> {
        let observer = terminal_observation::active();
        let identity = observer.and_then(|_| Correlation::terminal(update));
        let (observer, correlation) = observed_update(observer, identity)?;
        let trace = Self {
            observer,
            correlation,
            commit: Commit::default(),
        };
        trace.phase(Stage::TerminalDequeued, Outcome::Ok, None);
        Some(trace)
    }

    // formal: no decision — Record the caller's stage and outcome under this identity.
    pub fn phase(&self, stage: Stage, outcome: Outcome, started: Option<Instant>) {
        self.observer.record(
            self.correlation,
            stage,
            Details {
                outcome,
                retries: 0,
                last_retry: None,
                started,
                confirmed: None,
                turn: None,
                durable_cursor: None,
                release_attempt: None,
                wait: WaitMode::default(),
            },
        );
    }

    // formal: no decision — Run the commit in this scope and keep what it observed.
    pub async fn record<F: Future>(&mut self, future: F) -> F::Output {
        let (result, commit) = COMMIT
            .scope(Cell::new(self.commit), async {
                let result = future.await;
                (result, COMMIT.with(Cell::get))
            })
            .await;
        self.commit = commit;
        result
    }

    // formal: core — Name the retry after what the commit has already seen. | agent_output_telemetry::rules::retry_outcome
    pub fn retry(&mut self) {
        let outcome = retry_outcome(self.commit.retries.unknown_commit, OUTCOMES);
        self.commit.retry(outcome);
        self.result(outcome, None);
    }

    // formal: core — Name the result from the closed turn, the refusal and an unknown commit. | agent_output_telemetry::rules::terminal_outcome
    pub fn finish(
        &self,
        outcome: Option<&AgentUpdateOutcome>,
        error: Option<&AgentConversationError>,
    ) {
        let terminal = outcome.and_then(terminal_position);
        let outcome = terminal_outcome(
            terminal.is_some(),
            error.map(refusal),
            self.commit.retries.unknown_commit,
            OUTCOMES,
        );
        self.result(outcome, terminal);
    }

    // formal: core — Publish the confirmation time only with the entry that closed the turn. | agent_output_telemetry::rules::published_confirmation
    fn result(&self, outcome: Outcome, terminal: Option<(&AgentLogEntry, u64)>) {
        self.observer.record(
            self.correlation,
            Stage::TerminalCommitResult,
            Details {
                outcome,
                retries: self.commit.retries.count,
                last_retry: self.commit.last_retry,
                started: self.commit.started,
                confirmed: published_confirmation(terminal.is_some(), self.commit.confirmed),
                turn: terminal
                    .map(|(entry, turn)| Correlation::turn(entry.agent_id.as_str(), turn)),
                durable_cursor: terminal
                    .map(|(entry, _)| Correlation::durable(entry.agent_id.as_str(), entry.seq)),
                release_attempt: None,
                wait: WaitMode::default(),
            },
        );
    }
}

// formal: core — Find the first appended entry that ends the closed turn. | agent_output_telemetry::rules::closing_entry
fn terminal_position(outcome: &AgentUpdateOutcome) -> Option<(&AgentLogEntry, u64)> {
    let events: Vec<_> = outcome
        .appended
        .iter()
        .map(|entry| log_event(&entry.kind))
        .collect();
    closing_entry(outcome.turn_closed, &events)
        .map(|(index, turn)| (&outcome.appended[index], turn))
}

// formal: core — Name a recorder refusal for the terminal observer. | agent_output_telemetry::rules::refusal_outcome
pub fn conversation_result(error: &AgentConversationError) -> Outcome {
    refusal_outcome(refusal(error), OUTCOMES)
}
