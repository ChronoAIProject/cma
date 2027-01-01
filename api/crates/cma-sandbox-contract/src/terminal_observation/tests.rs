use super::*;
use agent_client_protocol_schema::v1::{PromptResponse, StopReason as TurnStopReason};
use crate::{PromptIdentity, RuntimeOutputReceipt, RuntimeOutputSource, RuntimeOutputUpdate};
use std::sync::Arc;

#[test]
fn terminal_identity_survives_envelopes_and_separates_turns_and_cursors() {
    let prompt = PromptIdentity::new("synthetic conversation", 1, 7);
    let terminal = ConversationUpdate::TurnEndedForPrompt {
        prompt_id: prompt.clone(),
        response: PromptResponse::new(TurnStopReason::Cancelled),
    };
    let (sender, _receiver) = tokio::sync::mpsc::channel(1);
    let source = RuntimeOutputSource {
        stream_id: "synthetic stream".into(),
        cursor: 31,
        native_conversation_id: "synthetic conversation".into(),
        payload_sha256: String::new(),
    };
    let wrapped = ConversationUpdate::RetainedEffect(RuntimeOutputUpdate::new(
        ConversationUpdate::RuntimeOutput {
            receipt: RuntimeOutputReceipt::new(source, sender),
            update: Some(RuntimeOutputUpdate::new(terminal.clone(), true)),
        },
        true,
    ));
    let correlation = Correlation::terminal(&terminal).unwrap();
    assert_eq!(Correlation::terminal(&wrapped), Some(correlation));
    assert_eq!(
        Correlation::terminal(&terminal.without_prompt_evidence()),
        None
    );
    assert_ne!(
        Correlation::turn("agent", 7),
        Correlation::durable("agent", 7)
    );
    assert_ne!(Correlation::turn("agent", 7), Correlation::turn("agent", 8));
    assert!(!correlation.to_string().contains(prompt.as_str()));
}

#[test]
fn terminal_observation_bounds_duplicate_stages() {
    let observer = Observer::new("fixture");
    let key = Correlation::turn("synthetic agent", 7);
    for _ in 0..2 {
        observer.record(key, Stage::TerminalRecordStarted, Details::default());
    }
    assert_eq!(observer.stages.lock().unwrap().seen.len(), 1);
    for turn in 0..MAX_STAGE_EVENTS + 3 {
        observer.record(
            Correlation::turn("synthetic agent", turn as u64),
            Stage::TerminalRecordStarted,
            Details::default(),
        );
    }
    assert_eq!(observer.stages.lock().unwrap().seen.len(), MAX_STAGE_EVENTS);
}

#[derive(Clone)]
struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn terminal_observation_accounts_for_completions_at_capacity() {
    let observer = Observer::new("fixture");
    let cursor = Correlation::durable("synthetic agent", 42);
    observer.record(cursor, Stage::TerminalRecordStarted, Details::default());
    for turn in 0..MAX_STAGE_EVENTS - 1 {
        observer.record(
            Correlation::turn("synthetic agent", turn as u64),
            Stage::TerminalRecordStarted,
            Details::default(),
        );
    }
    let logs = Arc::new(Mutex::new(Vec::new()));
    let sink = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .without_time()
        .with_ansi(false)
        .with_writer(move || LogWriter(sink.clone()))
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        observer.record(cursor, Stage::TerminalRecordStarted, Details::default());
        assert!(logs.lock().unwrap().is_empty());
        for _ in 0..2 {
            observer.record(
                cursor,
                Stage::TerminalCommitResult,
                Details {
                    durable_cursor: Some(cursor),
                    ..Details::default()
                },
            );
        }
        observer.record(cursor, Stage::PrefixFlushFinished, Details::default());
    });
    let output = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
    assert_eq!(
        output
            .lines()
            .filter(|line| line.contains("stage=\"terminal_observation_truncated\""))
            .count(),
        1,
        "{output}"
    );
    assert!(output.contains("elapsed_us="), "{output}");
    assert!(!output.contains(&cursor.to_string()), "{output}");
}
