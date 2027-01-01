use super::*;
use cma_conversation_service::live_output_recorder::UPDATE_RETRY_DELAY;
use crate::telemetry::agent_output::terminal::{commit_confirmed, commit_retry, commit_started};
use layer2_core::sandbox::{AgentLogEntry, AgentLogKind, AgentOutputCommit, AgentUpdateOutcome};
use layer3_adapter::{
    terminal_observation, PromptIdentity, PromptResponse, RuntimeOutputReceipt,
    RuntimeOutputSource, RuntimeOutputUpdate, TurnStopReason,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Logs {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

fn phase_time(line: &str, field: &str) -> u64 {
    line.split_whitespace()
        .find_map(|token| token.strip_prefix(field))
        .unwrap()
        .parse()
        .unwrap()
}

struct Recorder {
    source: RuntimeOutputSource,
    attempts: AtomicUsize,
    logs: Logs,
}

#[async_trait::async_trait]
impl AgentUpdateRecorder for Recorder {
    async fn record_update(
        &self,
        _: &AgentId,
        _: u64,
        _: &mut AgentMessageAssembly,
        _: &ConversationUpdate,
        _: String,
    ) -> Result<AgentUpdateOutcome, AgentConversationError> {
        unreachable!("the consumer takes the explicit commit receipt")
    }

    async fn record_output(
        &self,
        id: &AgentId,
        _: u64,
        _: &mut AgentMessageAssembly,
        update: &ConversationUpdate,
        appended_at: String,
    ) -> Result<AgentOutputCommit, AgentConversationError> {
        assert!(self
            .logs
            .text()
            .contains("stage=\"terminal_record_started\""));
        commit_started();
        if self.attempts.fetch_add(1, Ordering::Relaxed) == 0 {
            commit_retry(Outcome::Conflict);
            commit_retry(Outcome::UnknownCommit);
            return Err(AgentConversationError::Unavailable(
                "synthetic omit this detail".into(),
            ));
        }
        commit_confirmed(Some(tokio::time::Instant::now()));
        Ok(AgentOutputCommit {
            committed: update
                .delivery()
                .receipt
                .map(|receipt| receipt.source.clone()),
            outcome: AgentUpdateOutcome {
                turn_closed: true,
                appended: vec![AgentLogEntry {
                    agent_id: id.clone(),
                    seq: 42,
                    appended_at,
                    kind: AgentLogKind::TurnInterrupted { turn_sequence: 7 },
                }],
            },
        })
    }

    async fn flush_output(
        &self,
        _: &AgentId,
        _: u64,
        _: &mut AgentMessageAssembly,
        _: String,
    ) -> Result<Option<RuntimeOutputSource>, AgentConversationError> {
        let logs = self.logs.text();
        assert!(logs.contains("stage=\"terminal_relay_dequeued\""));
        assert!(logs.contains("stage=\"prefix_flush_started\""));
        assert!(!logs.contains("stage=\"terminal_record_started\""));
        tokio::time::sleep(Duration::from_secs(3)).await;
        Ok(Some(self.source.clone()))
    }
}

#[tokio::test(start_paused = true)]
async fn terminal_observation_preserves_flush_retry_and_ack_order() {
    terminal_observation::enable("synthetic");
    let logs = Logs::default();
    let writer = logs.clone();
    let _subscriber = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_env_filter("cma::agent_output::terminal=debug")
            .with_writer(move || writer.clone())
            .finish(),
    );
    // A parallel caller may reach the DEBUG callsite first. Register both
    // dispatches so its disabled interest cannot suppress our capture.
    let unobserved = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    tracing::dispatcher::with_default(&unobserved, || {
        assert!(terminal_observation::active().is_none());
    });
    for wrapped in [false, true] {
        logs.0.lock().unwrap().clear();
        let (send, mut ack) = mpsc::channel(1);
        let source = RuntimeOutputSource {
            stream_id: format!("synthetic stream {wrapped}"),
            cursor: 23,
            native_conversation_id: "synthetic omit this conversation".into(),
            payload_sha256: "a".repeat(64),
        };
        let recorder = Recorder {
            source: source.clone(),
            attempts: AtomicUsize::new(0),
            logs: logs.clone(),
        };
        let terminal = ConversationUpdate::TurnEndedForPrompt {
            prompt_id: PromptIdentity::new(&source.stream_id, 1, 7),
            response: PromptResponse::new(TurnStopReason::Cancelled),
        };
        let receipt = RuntimeOutputReceipt::new(source.clone(), send);
        let (update, mut pending) = if wrapped {
            (
                ConversationUpdate::RuntimeOutput {
                    receipt,
                    update: Some(RuntimeOutputUpdate::new(terminal, true)),
                },
                None,
            )
        } else {
            (terminal, Some(receipt))
        };
        let mut assembly = AgentMessageAssembly::default();
        let agent = AgentId("synthetic omit this agent".into());
        let mut processing = Box::pin(record_received(
            &recorder,
            &agent,
            1,
            &mut assembly,
            update,
            &mut pending,
        ));
        assert!(futures_util::poll!(&mut processing).is_pending());
        assert!(ack.try_recv().is_err());
        if !wrapped {
            tokio::time::advance(Duration::from_secs(3)).await;
            assert!(futures_util::poll!(&mut processing).is_pending());
            assert_eq!(ack.try_recv().unwrap(), source);
            let output = logs.text();
            let flush = output
                .lines()
                .find(|line| line.contains("stage=\"prefix_flush_finished\""))
                .unwrap();
            assert_eq!(
                phase_time(flush, "elapsed_us=") - phase_time(flush, "started_us="),
                3_000_000
            );
        }
        let uncertain = logs.text();
        assert!(uncertain.contains("result=\"unknown_commit\""));
        assert!(!uncertain.contains("durable_cursor="));
        assert!(!uncertain.contains("confirmed_us="));
        assert!(ack.try_recv().is_err());
        tokio::time::advance(UPDATE_RETRY_DELAY).await;
        processing.await.unwrap();
        if wrapped {
            assert_eq!(ack.try_recv().unwrap(), source);
        }
        assert!(ack.try_recv().is_err());
        let output = logs.text();
        let committed = output
            .lines()
            .find(|line| line.contains("durable_cursor="))
            .unwrap();
        assert_eq!(
            phase_time(committed, "confirmed_us=") - phase_time(committed, "started_us="),
            1_000_000
        );
        assert!(output.contains(&format!(
            "durable_cursor={}",
            terminal_observation::Correlation::durable(agent.as_str(), 42)
        )));
        assert!(!output.contains("synthetic omit this"));
    }
}
