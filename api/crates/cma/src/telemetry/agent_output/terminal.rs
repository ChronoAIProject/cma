use layer2_core::sandbox::{
    AgentConversationError, AgentLogEntry, AgentLogKind, AgentUpdateOutcome,
};
use layer3_adapter::{
    terminal_observation::{self, Correlation, Details, Observer, Outcome, Stage},
    ConversationUpdate,
};
use std::{cell::Cell, future::Future};
use tokio::time::Instant;

tokio::task_local! { static COMMIT: Cell<Commit>; }

#[derive(Clone, Copy, Default)]
struct Commit {
    started: Option<Instant>,
    confirmed: Option<Instant>,
    retries: u16,
    last_retry: Option<Outcome>,
    unknown: bool,
}

impl Commit {
    fn retry(&mut self, outcome: Outcome) {
        self.retries = self.retries.saturating_add(1);
        self.last_retry = Some(outcome);
        self.unknown |= matches!(outcome, Outcome::UnknownCommit);
    }
}

pub(crate) fn commit_started() {
    let _ = COMMIT.try_with(|scope| {
        let mut stats = scope.get();
        stats.started.get_or_insert_with(Instant::now);
        scope.set(stats);
    });
}

pub(crate) fn commit_retry(outcome: Outcome) {
    let _ = COMMIT.try_with(|scope| {
        let mut stats = scope.get();
        stats.retry(outcome);
        scope.set(stats);
    });
}

pub(crate) fn commit_is_observed() -> bool {
    COMMIT.try_with(|_| ()).is_ok()
}

pub(crate) fn commit_confirmed(at: Option<Instant>) {
    let Some(at) = at else { return };
    let _ = COMMIT.try_with(|scope| {
        let mut stats = scope.get();
        stats.confirmed = Some(at);
        scope.set(stats);
    });
}

pub(crate) struct TerminalObservation {
    observer: &'static Observer,
    correlation: Correlation,
    commit: Commit,
}

impl TerminalObservation {
    pub(crate) fn dequeue(update: &ConversationUpdate) -> Option<Self> {
        let observer = terminal_observation::active()?;
        let correlation = Correlation::terminal(update)?;
        let trace = Self {
            observer,
            correlation,
            commit: Commit::default(),
        };
        trace.phase(Stage::TerminalDequeued, Outcome::Ok, None);
        Some(trace)
    }

    pub(crate) fn phase(&self, stage: Stage, outcome: Outcome, started: Option<Instant>) {
        self.observer.record(
            self.correlation,
            stage,
            Details {
                outcome,
                started,
                ..Details::default()
            },
        );
    }

    pub(crate) async fn record<F: Future>(&mut self, future: F) -> F::Output {
        let (result, commit) = COMMIT
            .scope(Cell::new(self.commit), async {
                let result = future.await;
                (result, COMMIT.with(Cell::get))
            })
            .await;
        self.commit = commit;
        result
    }

    pub(crate) fn retry(&mut self) {
        let outcome = if self.commit.unknown {
            Outcome::UnknownCommit
        } else {
            Outcome::Unavailable
        };
        self.commit.retry(outcome);
        self.result(outcome, None);
    }

    pub(crate) fn finish(
        &self,
        outcome: Option<&AgentUpdateOutcome>,
        error: Option<&AgentConversationError>,
    ) {
        let terminal = outcome
            .filter(|outcome| outcome.turn_closed)
            .and_then(|outcome| outcome.appended.iter().find_map(terminal_position));
        let outcome = match (terminal, error) {
            (Some(_), _) => Outcome::Ok,
            (_, Some(AgentConversationError::Unavailable(_))) if self.commit.unknown => {
                Outcome::UnknownCommit
            }
            (_, Some(error)) => conversation_result(error),
            _ => Outcome::TargetChanged,
        };
        self.result(outcome, terminal);
    }

    fn result(&self, outcome: Outcome, terminal: Option<(&AgentLogEntry, u64)>) {
        self.observer.record(
            self.correlation,
            Stage::TerminalCommitResult,
            Details {
                outcome,
                retries: self.commit.retries,
                last_retry: self.commit.last_retry,
                started: self.commit.started,
                confirmed: terminal.and(self.commit.confirmed),
                turn: terminal
                    .map(|(entry, turn)| Correlation::turn(entry.agent_id.as_str(), turn)),
                durable_cursor: terminal
                    .map(|(entry, _)| Correlation::durable(entry.agent_id.as_str(), entry.seq)),
                ..Details::default()
            },
        );
    }
}

fn terminal_position(entry: &AgentLogEntry) -> Option<(&AgentLogEntry, u64)> {
    match entry.kind {
        AgentLogKind::TurnCompleted { turn_sequence }
        | AgentLogKind::TurnInterrupted { turn_sequence }
        | AgentLogKind::TurnFailed { turn_sequence, .. } => Some((entry, turn_sequence)),
        _ => None,
    }
}

pub(crate) fn conversation_result(error: &AgentConversationError) -> Outcome {
    match error {
        AgentConversationError::Unavailable(_) => Outcome::Unavailable,
        AgentConversationError::StaleGeneration => Outcome::OwnerChanged,
        AgentConversationError::NotFound | AgentConversationError::InvalidState(_) => {
            Outcome::TargetChanged
        }
        _ => Outcome::Aborted,
    }
}
