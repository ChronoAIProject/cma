//! Only durable output acknowledgements extend native RPC idleness.
use std::{future::Future, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitError {
    Lost,
    Unanswered,
    Stalled,
}

// formal: blocked — Read the original wire method. | UTF-8 method matching | Only the three handshake calls may use durable output progress. | startup_idle_deadline_advances_only_after_durable_ack_progress
pub fn follows_output(method: &str) -> bool {
    matches!(method, "initialize" | "session/load" | "session/resume")
}

/// The original durable output receiver owns the pending watch operation.
pub trait OutputProgress: Send {
    fn advanced(&mut self) -> impl Future<Output = bool> + Send + '_;
}

// formal: blocked — Reset the idle deadline only after successful durable progress. | Tokio timer and provider watch | Keep the existing outer sign-in deadline across watch shutdown and abandon only the idle timer. | acp_evidence_tests::pending_response_outlives_progress_shutdown
pub async fn wait<T, E>(
    mut waiting: impl Future<Output = Result<T, E>> + Unpin,
    deadline: Duration,
    progress: Option<impl OutputProgress>,
) -> Result<T, WaitError> {
    let Some(mut changed) = progress else {
        return tokio::time::timeout(deadline, waiting)
            .await
            .map_err(|_| WaitError::Unanswered)?
            .map_err(|_| WaitError::Lost);
    };
    let idle = tokio::time::sleep(deadline);
    tokio::pin!(idle);
    loop {
        tokio::select! {
            result=&mut waiting=>return result.map_err(|_|WaitError::Lost),
            _=&mut idle=>return Err(WaitError::Stalled),
            advanced=changed.advanced()=>{
                if !advanced{return waiting.await.map_err(|_|WaitError::Lost);}
                idle.as_mut().reset(tokio::time::Instant::now()+deadline);
            }
        }
    }
}

// formal: blocked — Return the original owned frame or original diagnostic. | Admitted frame and error rendering | Never turn a JSON RPC error into a successful result, even if a result field also exists. | acp_evidence_tests::rpc_error_wins_even_with_a_result
pub fn result<F: std::ops::Deref<Target = serde_json::Value>, E>(
    frame: F,
    deny: impl FnOnce(&serde_json::Value) -> E,
    extract: impl FnOnce(F) -> F,
) -> Result<F, E> {
    if let Some(error) = frame.get("error") {
        return Err(deny(error));
    }
    Ok(extract(frame))
}

impl OutputProgress for cma_sandbox_contract::ingress_budget::observation::DeliveryWatchReceiver<u64> {
    // formal: no decision — Await the original watch and project its success tag.
    async fn advanced(&mut self) -> bool {
        self.changed().await.is_ok()
    }
}
