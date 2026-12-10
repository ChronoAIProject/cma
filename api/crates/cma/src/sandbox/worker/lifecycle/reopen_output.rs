#![cfg(test)]

use std::future::Future;
use std::time::Duration;

use futures_util::FutureExt as _;
use layer2_core::sandbox::store::AgentReopenGuard;
use layer2_core::sandbox::{AgentConversationError, AgentMessageAssembly, AgentUpdateRecorder};
use layer2_core::{now_rfc3339, AgentId};
use layer3_adapter::{AdapterError, ConversationUpdate};
use tokio::sync::mpsc;

const OUTPUT_REFUSED: &str =
    "durable reopen output was refused: runtime output receipt is not contiguous with its conversation";

enum RecordingError {
    Discontinuity,
    Adapter(AdapterError),
}

/// Acknowledge output after the fenced Agent restart recorder commits it.
pub(crate) async fn drain<T>(
    operation: impl Future<Output = layer3_adapter::Result<T>>,
    receiver: &mut mpsc::Receiver<ConversationUpdate>,
    recorder: &dyn AgentUpdateRecorder,
    agent_id: &AgentId,
    guard: &AgentReopenGuard,
    terminal_discontinuity: bool,
) -> layer3_adapter::Result<T> {
    tokio::pin!(operation);
    let mut assembly = AgentMessageAssembly::default();
    loop {
        tokio::select! {
            biased;
            result = &mut operation => return result,
            update = receiver.recv() => {
                let Some(update) = update else {
                    return prefer_opening_failure(operation.as_mut(), AdapterError::Unavailable("reopen output receiver ended".into()));
                };
                let delivery = update.delivery();
                let receipt = match (delivery.receipt, delivery.effect) {
                    (Some(receipt), _) => Some(receipt),
                    (None, Some(ConversationUpdate::Lost { .. })) => {
                        return Err(AdapterError::Unavailable(
                            "reopen output contains a gap".into(),
                        ));
                    }
                    (None, _) => None,
                };
                let recording = async {
                    loop {
                        match recorder.record_reopen_update(agent_id, guard, &mut assembly, &update, now_rfc3339()).await {
                            Ok(_) => break,
                            Err(AgentConversationError::Unavailable(_)) => tokio::time::sleep(Duration::from_secs(1)).await,
                            Err(AgentConversationError::ReopenOutputDiscontinuity) if terminal_discontinuity => {
                                return Err(RecordingError::Discontinuity);
                            }
                            Err(error) => return Err(RecordingError::Adapter(AdapterError::Unavailable(format!("durable reopen output was refused: {error}")))),
                        }
                    }
                    if let Some(receipt) = receipt {
                        receipt.acknowledge().await.map_err(RecordingError::Adapter)?;
                    }
                    Ok(())
                };
                tokio::pin!(recording);
                let mut completed = None;
                let recorded = loop {
                    // Tool confirmation inside the opener can hold the Agent
                    // writer needed by this receipt and by accepted stop work.
                    // Drive it through recording/retry/ACK, but finish custody
                    // of this update before handing off a completed channel.
                    tokio::select! {
                        result = &mut operation, if completed.is_none() => completed = Some(result),
                        result = &mut recording => break result,
                    }
                };
                match recorded {
                    Ok(()) => {}
                    Err(RecordingError::Discontinuity) => {
                        return Err(AdapterError::Rejected(OUTPUT_REFUSED.into()));
                    }
                    Err(RecordingError::Adapter(error)) => return match completed {
                        Some(Err(original)) => Err(original),
                        Some(Ok(_)) => Err(error),
                        None => prefer_opening_failure(operation.as_mut(), error),
                    },
                }
                if let Some(result) = completed {
                    return result;
                }
            }
        }
    }
}

/// Opening may have failed while the fenced recorder was committing. Its
/// cleanup closes ACK ownership, but must not replace the original refusal.
/// Poll once: an unresolved open cannot delay custody failure, and even an
/// opening success cannot make a failed output acknowledgement successful.
fn prefer_opening_failure<T>(
    operation: impl Future<Output = layer3_adapter::Result<T>>,
    output_error: AdapterError,
) -> layer3_adapter::Result<T> {
    match operation.now_or_never() {
        Some(Err(error)) => Err(error),
        Some(Ok(_)) | None => Err(output_error),
    }
}

#[path = "reopen_output_tests.rs"]
mod tests;
