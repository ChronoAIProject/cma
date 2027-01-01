//! The bounded wait for the stored result of a commit whose answer was lost.

use std::future::Future;
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio::task::{JoinError, JoinHandle};

pub mod rules;
use rules::{reconciliation_answer, ReconciliationAnswer, ReconciliationEnd};

const RECONCILIATION_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_PENDING_RECONCILIATIONS: usize = 16;
static RECONCILIATION_SLOTS: Semaphore = Semaphore::const_new(MAX_PENDING_RECONCILIATIONS);

/// Bound reconciliation without cancelling a Mongo driver future mid-command.
/// The future runs in a new task. A caller with task-local state wraps the future first.
// formal: blocked — Wait at most 30 seconds. | Tokio timer | No choice here. | reconciliation_wait::a_full_reconciliation_list_starts_no_other
pub async fn wait_for_reconciliation<F, T>(context: &'static str, future: F) -> Result<T, String>
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    wait_for_reconciliation_with_deadline(context, RECONCILIATION_TIMEOUT, future).await
}

#[doc(hidden)]
// formal: core — Run the reconciliation in its own task and answer by how it ended before the deadline. | Tokio task, timer and semaphore | One process has 16 slots. A task keeps its slot until its own end, also after a late answer. | reconciliation_wait::rules::reconciliation_answer
pub async fn wait_for_reconciliation_with_deadline<F, T>(
    context: &'static str,
    deadline: Duration,
    future: F,
) -> Result<T, String>
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let permit = RECONCILIATION_SLOTS.try_acquire().map_err(|_| {
        format!(
            "{context} cannot start while {MAX_PENDING_RECONCILIATIONS} prior reconciliations remain pending"
        )
    })?;
    let mut task = tokio::spawn(async move {
        let _permit = permit;
        future.await
    });
    let ended = match tokio::time::timeout(deadline, &mut task).await {
        Ok(Ok(result)) => ReconciliationEnd::Finished(result),
        Ok(Err(error)) => ReconciliationEnd::Stopped(error),
        Err(_) => ReconciliationEnd::Late,
    };
    match reconciliation_answer(ended) {
        ReconciliationAnswer::Result(result) => Ok(result),
        ReconciliationAnswer::Lost(error) => Err(lost_reconciliation(context, &error)),
        ReconciliationAnswer::RunsOn => Err(late_reconciliation(context, deadline, task)),
    }
}

// formal: blocked — Report a task that ended without a result. | Tokio task error | No choice here. | reconciliation_wait::a_late_reconciliation_is_refused_but_runs_to_its_end
fn lost_reconciliation(context: &'static str, error: &JoinError) -> String {
    tracing::error!(
        context,
        panicked = error.is_panic(),
        "reconciliation task terminated"
    );
    format!("{context} task terminated before completion")
}

// formal: blocked — Leave a late task running, log its later end and report the deadline. | Tokio task | Both later ends are only logged. | reconciliation_wait::a_late_reconciliation_is_refused_but_runs_to_its_end
fn late_reconciliation<T: Send + 'static>(
    context: &'static str,
    deadline: Duration,
    task: JoinHandle<T>,
) -> String {
    tracing::warn!(
        context,
        deadline_seconds = deadline.as_secs(),
        "reconciliation exceeded its deadline and will finish in the background"
    );
    tokio::spawn(async move {
        match task.await {
            Ok(_) => tracing::info!(context, "timed-out reconciliation finished"),
            Err(error) => tracing::error!(
                context,
                panicked = error.is_panic(),
                "timed-out reconciliation task terminated"
            ),
        }
    });
    format!(
        "{context} exceeded its {} second deadline",
        deadline.as_secs()
    )
}
