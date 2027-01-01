use std::future::Future;
use std::time::Duration;

use futures_util::FutureExt as _;
use layer2_core::sandbox::store::AgentReopenGuard;
use layer2_core::sandbox::{AgentConversationError, AgentMessageAssembly, AgentUpdateRecorder};
use layer2_core::{now_rfc3339, AgentId};
use layer3_adapter::{AdapterError, ConversationUpdate};
use tokio::sync::mpsc;

use super::reopen_output_rules::{
    reopen_output_failure, reopen_output_receipt, reopen_recording_failure, ReopenRecordingAction,
    ReopenRecordingFailure,
};

const OUTPUT_REFUSED: &str =
    "durable reopen output was refused: runtime output receipt is not contiguous with its conversation";

enum RecordingError {
    Discontinuity,
    Adapter(AdapterError),
}

/// Acknowledge output after the fenced Agent restart recorder commits it.
// formal: blocked — Poll the opener and commit and acknowledge the exact delivered output with the original retry and refusal order. | tokio select, AgentUpdateRecorder and RuntimeOutputReceipt::acknowledge | reopen_output_receipt, reopen_recording_failure, reopen_output_failure | reopen_output_driver::tests::reopen_ack_follows_commit_even_when_handshake_then_fails
pub async fn drain<T>(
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
                let receipt = reopen_output_receipt(
                    delivery.receipt,
                    matches!(delivery.effect, Some(ConversationUpdate::Lost { .. })),
                ).map_err(|()| AdapterError::Unavailable("reopen output contains a gap".into()))?;
                let recording = async {
                    loop {
                        match recorder.record_reopen_update(agent_id, guard, &mut assembly, &update, now_rfc3339()).await {
                            Ok(_) => break,
                            Err(error) => match reopen_recording_failure(
                                recording_failure(&error), terminal_discontinuity,
                            ) {
                                ReopenRecordingAction::Retry => tokio::time::sleep(Duration::from_secs(1)).await,
                                ReopenRecordingAction::TerminalDiscontinuity => return Err(RecordingError::Discontinuity),
                                ReopenRecordingAction::Refuse => return Err(RecordingError::Adapter(AdapterError::Unavailable(format!("durable reopen output was refused: {error}")))),
                            },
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
                        Some(result) => Err(reopen_output_failure(Some(result), error)),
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
// formal: blocked — Poll the original opening future at most once and pass the actual observation to the exact error selection. | FutureExt::now_or_never | reopen_output_failure | reopen_output_driver::tests::closed_update_receiver_preserves_an_open_failure_finishing_cleanup
fn prefer_opening_failure<T>(
    operation: impl Future<Output = layer3_adapter::Result<T>>,
    output_error: AdapterError,
) -> layer3_adapter::Result<T> {
    Err(reopen_output_failure(
        operation.now_or_never(),
        output_error,
    ))
}

// formal: blocked — Project the original recorder error exhaustively without selecting retry or terminal disposition. | AgentConversationError | reopen_recording_failure | reopen_output_driver::tests::recorder_failure_bridge_preserves_all_original_variants
fn recording_failure(error: &AgentConversationError) -> ReopenRecordingFailure {
    match error {
        AgentConversationError::NotFound => ReopenRecordingFailure::NotFound,
        AgentConversationError::StaleGeneration => ReopenRecordingFailure::StaleGeneration,
        AgentConversationError::InvalidState(_) => ReopenRecordingFailure::InvalidState,
        AgentConversationError::Corrupt(_) => ReopenRecordingFailure::Corrupt,
        AgentConversationError::ReopenOutputDiscontinuity => {
            ReopenRecordingFailure::ReopenOutputDiscontinuity
        }
        AgentConversationError::CapacityExceeded => ReopenRecordingFailure::CapacityExceeded,
        AgentConversationError::Unavailable(_) => ReopenRecordingFailure::Unavailable,
    }
}

#[cfg(test)]
#[path = "reopen_output_tests.rs"]
mod tests;
