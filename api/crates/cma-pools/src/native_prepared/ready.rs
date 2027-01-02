//! Retry a prepared member's Ready probe without changing its custody.

use std::{future::Future, pin::Pin, time::Duration};

use crate::ready_probe_policy::{should_retry_ready_probe, ReadyProbeErrorKind, ReadyProbeStage};

const RETRY_DELAY: Duration = Duration::from_secs(5);
const RETRY_BUDGET: Duration = Duration::from_secs(10);

pub enum ReadyProbeReport<'a, E> {
    Failed { error: &'a E, retrying: bool },
    TimedOut,
}

pub type ReadyProbeFuture<'a, T, E> = Pin<Box<dyn Future<Output = Result<T, E>> + Send + 'a>>;

/// Run the original probe and give at most one retry a shared runtime and session budget.
// formal: blocked — Keep the original probe result and retry budget. | Tokio time, caller probe and report effects | should_retry_ready_probe dispatches the one retry. The caller receives the exact failed or timed-out stage and the terminal result. | ready_probe_retries_once_with_one_deadline_for_both_stages
pub async fn retry_prepared_ready_probe<Context, T, E>(
    context: &mut Context,
    mut probe: impl for<'a> FnMut(
        &'a mut Context,
        &'a mut ReadyProbeStage,
    ) -> ReadyProbeFuture<'a, T, E>,
    classify: impl FnOnce(&E) -> ReadyProbeErrorKind,
    mut report: impl FnMut(ReadyProbeStage, u8, ReadyProbeReport<'_, E>),
    timeout_error: impl FnOnce() -> E,
) -> Result<T, E> {
    let mut stage = ReadyProbeStage::Runtime;
    let error = match probe(context, &mut stage).await {
        Ok(verified) => return Ok(verified),
        Err(error) => error,
    };
    let retrying = should_retry_ready_probe(stage, classify(&error));
    report(
        stage,
        1,
        ReadyProbeReport::Failed {
            error: &error,
            retrying,
        },
    );
    if !retrying {
        return Err(error);
    }

    // The caller retains and renews the claim throughout both probes.
    tokio::time::sleep(RETRY_DELAY).await;
    match tokio::time::timeout(RETRY_BUDGET, probe(context, &mut stage)).await {
        Ok(Ok(verified)) => Ok(verified),
        Ok(Err(error)) => {
            report(
                stage,
                2,
                ReadyProbeReport::Failed {
                    error: &error,
                    retrying: false,
                },
            );
            Err(error)
        }
        Err(_) => {
            report(stage, 2, ReadyProbeReport::TimedOut);
            Err(timeout_error())
        }
    }
}
