//! Opt-in, process-local observations of terminal delivery.
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    sync::{Mutex, OnceLock},
};
use tokio::time::Instant;

use crate::ConversationUpdate;

const MAX_STAGE_EVENTS: usize = 8192;
static OBSERVER: OnceLock<Observer> = OnceLock::new();

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Stage {
    AcpTerminalReceived,
    TerminalRelayEntered,
    TerminalRelayDequeued,
    TerminalDequeued,
    PrefixFlushStarted,
    PrefixFlushFinished,
    TerminalRecordStarted,
    TerminalCommitResult,
    TerminalReleaseResult,
}

impl Stage {
    fn label(self) -> &'static str {
        match self {
            Self::AcpTerminalReceived => "acp_terminal_received",
            Self::TerminalRelayEntered => "terminal_relay_entered",
            Self::TerminalRelayDequeued => "terminal_relay_dequeued",
            Self::TerminalDequeued => "terminal_relay_dequeued",
            Self::PrefixFlushStarted => "prefix_flush_started",
            Self::PrefixFlushFinished => "prefix_flush_finished",
            Self::TerminalRecordStarted => "terminal_record_started",
            Self::TerminalCommitResult => "terminal_commit_result",
            Self::TerminalReleaseResult => "terminal_release_result",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Outcome {
    #[default]
    Ok,
    Pending,
    Conflict,
    UnknownCommit,
    Unavailable,
    IdentityChanged,
    OwnerChanged,
    TargetChanged,
    Aborted,
}

impl Outcome {
    fn label(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Pending => "pending",
            Self::Conflict => "conflict",
            Self::UnknownCommit => "unknown_commit",
            Self::Unavailable => "unavailable",
            Self::IdentityChanged => "identity_changed",
            Self::OwnerChanged => "owner_changed",
            Self::TargetChanged => "target_changed",
            Self::Aborted => "aborted",
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub enum WaitMode {
    #[default]
    Absent,
    Shared,
    Head,
    Fallback,
}

impl WaitMode {
    fn label(self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::Shared => "shared",
            Self::Head => "head",
            Self::Fallback => "fallback",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Correlation([u8; 32]);

impl Correlation {
    fn digest(domain: &[u8], identity: &[u8], sequence: u64) -> Self {
        let mut hash = Sha256::new();
        hash.update(domain);
        hash.update((identity.len() as u64).to_be_bytes());
        hash.update(identity);
        hash.update(sequence.to_be_bytes());
        Self(hash.finalize().into())
    }

    pub fn durable(agent_id: &str, sequence: u64) -> Self {
        Self::digest(b"cma-terminal-durable-v1", agent_id.as_bytes(), sequence)
    }

    pub fn turn(agent_id: &str, turn_sequence: u64) -> Self {
        Self::digest(b"cma-terminal-turn-v1", agent_id.as_bytes(), turn_sequence)
    }

    pub fn terminal(update: &ConversationUpdate) -> Option<Self> {
        let delivery = update.delivery();
        match delivery.effect? {
            ConversationUpdate::TurnEndedForPrompt { prompt_id, .. }
            | ConversationUpdate::FailedForPrompt { prompt_id, .. } => Some(Self::digest(
                b"cma-terminal-prompt-v1",
                prompt_id.as_str().as_bytes(),
                0,
            )),
            ConversationUpdate::TurnEnded(_) | ConversationUpdate::Failed { .. } => {
                let source = &delivery.receipt?.source;
                Some(Self::digest(
                    b"cma-terminal-native-output-v1",
                    source.stream_id.as_bytes(),
                    source.cursor,
                ))
            }
            _ => None,
        }
    }

    #[doc(hidden)]
    pub fn retained_terminal(update: &ConversationUpdate) -> Option<Self> {
        Self::terminal(update)
    }
}

impl std::fmt::Display for Correlation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{:x}",
            sha2::digest::Output::<Sha256>::from(self.0)
        )
    }
}

#[derive(Default)]
pub struct Details {
    pub outcome: Outcome,
    pub retries: u16,
    pub last_retry: Option<Outcome>,
    pub started: Option<Instant>,
    pub confirmed: Option<Instant>,
    pub turn: Option<Correlation>,
    pub durable_cursor: Option<Correlation>,
    pub release_attempt: Option<uuid::Uuid>,
    pub wait: WaitMode,
}

#[derive(Eq, Hash, PartialEq)]
struct StageKey {
    correlation: Correlation,
    stage: Stage,
    result: Option<Outcome>,
    release_attempt: Option<uuid::Uuid>,
}

#[derive(Default)]
struct StageBudget {
    seen: HashSet<StageKey>,
    truncated: bool,
}

pub struct Observer {
    build: &'static str,
    process: uuid::Uuid,
    started: Instant,
    stages: Mutex<StageBudget>,
}

impl Observer {
    fn new(build: &'static str) -> Self {
        Self {
            build,
            // One incarnation per service process, independent of delivery retries.
            process: uuid::Uuid::new_v4(),
            started: Instant::now(),
            stages: Mutex::new(StageBudget::default()),
        }
    }

    pub fn record(&self, correlation: Correlation, stage: Stage, details: Details) {
        let Ok(mut stages) = self.stages.lock() else {
            return;
        };
        let result = matches!(
            stage,
            Stage::TerminalCommitResult | Stage::TerminalReleaseResult
        )
        .then_some(details.outcome);
        let key = StageKey {
            correlation,
            stage,
            result,
            release_attempt: details.release_attempt,
        };
        if stages.seen.len() >= MAX_STAGE_EVENTS {
            if !stages.truncated && !stages.seen.contains(&key) {
                stages.truncated = true;
                let elapsed_us = self.elapsed_us();
                drop(stages);
                tracing::debug!(
                    target: "cma::agent_output::terminal",
                    parent: None,
                    build = self.build,
                    process_generation = %self.process,
                    elapsed_us,
                    stage = "terminal_observation_truncated",
                    stage_limit = MAX_STAGE_EVENTS,
                    "terminal delivery observation capacity reached"
                );
            }
            return;
        }
        if !stages.seen.insert(key) {
            return;
        }
        let elapsed_us = self.elapsed_us();
        drop(stages);
        tracing::debug!(
            target: "cma::agent_output::terminal",
            parent: None,
            build = self.build,
            process_generation = %self.process,
            elapsed_us,
            started_us = details.started.map(|at| at.saturating_duration_since(self.started).as_micros() as u64),
            confirmed_us = details.confirmed.map(|at| at.saturating_duration_since(self.started).as_micros() as u64),
            correlation = %correlation,
            turn = details.turn.map(tracing::field::display),
            durable_cursor = details.durable_cursor.map(tracing::field::display),
            release_attempt = details.release_attempt.map(tracing::field::display),
            stage = stage.label(),
            boundary = match stage {
                Stage::AcpTerminalReceived => "acp_receive",
                Stage::TerminalRelayEntered | Stage::TerminalRelayDequeued => "update_relay",
                Stage::TerminalReleaseResult => "event_stream",
                _ => "am_recorder",
            },
            result = details.outcome.label(),
            retries = details.retries,
            last_retry = details.last_retry.map(Outcome::label),
            wait = details.wait.label(),
            "terminal delivery stage"
        );
    }

    fn elapsed_us(&self) -> u64 {
        self.started.elapsed().as_micros() as u64
    }
}

/// Configure once at the executable's startup boundary.
pub fn enable(build: &'static str) {
    OBSERVER.get_or_init(|| Observer::new(build));
}

pub fn active() -> Option<&'static Observer> {
    OBSERVER
        .get()
        .filter(|_| tracing::enabled!(target: "cma::agent_output::terminal", tracing::Level::DEBUG))
}

#[cfg(test)]
#[test]
fn terminal_replay_requires_a_prompt_or_a_retained_source() {
    use agent_client_protocol_schema::v1::{PromptResponse, StopReason as TurnStopReason};
    use crate::{RuntimeOutputReceipt, RuntimeOutputSource, RuntimeOutputUpdate};

    let terminal = ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn));
    assert_eq!(Correlation::terminal(&terminal), None);
    let (ack, _receiver) = tokio::sync::mpsc::channel(1);
    let source = |stream: &str, cursor| RuntimeOutputSource {
        stream_id: stream.to_owned(),
        cursor,
        native_conversation_id: "fixture".into(),
        payload_sha256: "a".repeat(64),
    };
    let delivery = |stream, cursor| ConversationUpdate::RuntimeOutput {
        receipt: RuntimeOutputReceipt::new(source(stream, cursor), ack.clone()),
        update: Some(RuntimeOutputUpdate::new(terminal.clone(), true)),
    };
    let retained = Correlation::terminal(&delivery("fixture-stream", 15)).unwrap();
    assert_eq!(
        Correlation::terminal(&delivery("fixture-stream", 15)),
        Some(retained)
    );
    assert_ne!(
        Correlation::terminal(&delivery("fixture-stream", 16)),
        Some(retained)
    );
    assert_ne!(
        Correlation::terminal(&delivery("other-stream", 15)),
        Some(retained)
    );
}

#[cfg(test)]
mod tests;
