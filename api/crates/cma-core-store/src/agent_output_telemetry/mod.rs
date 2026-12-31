//! Fixed-cardinality observations of one recorder attempt, without payloads.

pub mod rules;
pub mod terminal;

use layer2_core::sandbox::AgentConversationError;
use rules::{attempt_name, record_refusal, RecordRefusal, RefusalEvidence};
use std::{
    future::Future,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};

tokio::task_local! { static COMMANDS: Arc<Commands>; }

struct Commands {
    count: AtomicU64,
    labels: Mutex<(&'static str, &'static str)>,
}
impl Default for Commands {
    // formal: no decision — Start at zero commands with the labels of an attempt that never returned.
    fn default() -> Self {
        Self {
            count: AtomicU64::new(0),
            labels: Mutex::new(("unclassified", "cancelled")),
        }
    }
}
impl Drop for Commands {
    // formal: no decision — Emit the counted commands once under the labels that were set last.
    fn drop(&mut self) {
        let (category, outcome) = *self.labels.lock().expect("output metric labels poisoned");
        // A timed-out reconciliation may keep running. Emit once its final
        // inherited observer drops, including those real command attempts.
        metrics::histogram!("cma_agent_output_mongo_commands", "category" => category, "outcome" => outcome)
            .record(self.count.load(Ordering::Relaxed) as f64);
    }
}

// formal: no decision — Add one command to the attempt that is running, if any.
pub fn command_started() {
    // No observer is normal for commands outside an output-recording attempt.
    let _ = COMMANDS.try_with(|commands| commands.count.fetch_add(1, Ordering::Relaxed));
}

/// Count the commands that one future starts, without emitting an attempt.
// formal: no decision — Run the future in its own scope and return that scope's count.
pub async fn count_commands<F: Future>(future: F) -> (F::Output, u64) {
    let observed = Arc::new(Commands::default());
    let result = COMMANDS.scope(observed.clone(), future).await;
    (result, observed.count.load(Ordering::Relaxed))
}

/// Capture before spawning: task-local state is not inherited by Tokio tasks.
// formal: blocked — Carry the running attempt into spawned work and leave work without an attempt as it is. | tokio task_local | Only the runtime knows whether an attempt is running. | agent_output_telemetry::tests::detached_reconciliation_retains_its_original_command_observer
pub fn inherit_commands<F: Future>(future: F) -> impl Future<Output = F::Output> {
    let inherited = COMMANDS.try_with(Clone::clone).ok();
    async move {
        match inherited {
            Some(commands) => COMMANDS.scope(commands, future).await,
            None => future.await,
        }
    }
}

// formal: core — Read which known refusal the recorder returned and name it. | agent_output_telemetry::rules::record_refusal
fn refusal(error: &AgentConversationError) -> RecordRefusal {
    record_refusal(RefusalEvidence {
        unavailable: matches!(error, AgentConversationError::Unavailable(_)),
        stale_generation: matches!(error, AgentConversationError::StaleGeneration),
        capacity: matches!(error, AgentConversationError::CapacityExceeded),
        target_changed: matches!(
            error,
            AgentConversationError::NotFound | AgentConversationError::InvalidState(_)
        ),
    })
}

// formal: core — Time one attempt and emit it under the label of its result. | agent_output_telemetry::rules::attempt_name
pub async fn observe<F, T>(future: F) -> Result<T, AgentConversationError>
where
    F: Future<Output = Result<T, AgentConversationError>>,
{
    let commands = Arc::new(Commands::default());
    let started = Instant::now();
    let (result, category) = COMMANDS
        .scope(
            commands.clone(),
            layer2_core::sandbox::observe_agent_output(future),
        )
        .await;
    let outcome = attempt_name(result.as_ref().err().map(refusal));
    let category = category.label();
    *commands
        .labels
        .lock()
        .expect("output metric labels poisoned") = (category, outcome);
    metrics::counter!("cma_agent_output_record_attempts_total", "category" => category, "outcome" => outcome).increment(1);
    metrics::histogram!("cma_agent_output_record_seconds", "category" => category, "outcome" => outcome).record(started.elapsed().as_secs_f64());
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn command_scope_excludes_unrelated_work_and_counts_errors() {
        let a = Arc::new(Commands::default());
        let b = Arc::new(Commands::default());
        let first = COMMANDS.scope(a.clone(), async {
            command_started();
            tokio::task::yield_now().await;
            command_started();
        });
        let second = COMMANDS.scope(b.clone(), async {
            command_started();
        });
        tokio::join!(first, second);
        command_started();
        assert_eq!(a.count.load(Ordering::Relaxed), 2);
        assert_eq!(b.count.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn detached_reconciliation_retains_its_original_command_observer() {
        let observed = Arc::new(Commands::default());
        let (send, receive) = tokio::sync::oneshot::channel();
        let task = COMMANDS.sync_scope(observed.clone(), || {
            command_started();
            tokio::spawn(inherit_commands(async move {
                receive.await.unwrap();
                command_started();
            }))
        });
        assert_eq!(observed.count.load(Ordering::Relaxed), 1);
        send.send(()).unwrap();
        task.await.unwrap();
        assert_eq!(observed.count.load(Ordering::Relaxed), 2);
    }
}
