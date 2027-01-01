use std::sync::{Arc, Weak};
use std::time::Duration;

use cma_core_store::agent_output_telemetry::terminal::{conversation_result, TerminalObservation};
use layer2_core::agent_ownership::{Authority, OwnershipError};
use layer2_core::sandbox::{AgentConversationError, AgentMessageAssembly, AgentUpdateRecorder};
use layer2_core::{now_rfc3339, AgentId};
use layer3_adapter::{
    terminal_observation::{Outcome, Stage},
    ConversationUpdate,
};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;

use super::{LiveAgentAttachmentIdentity, LiveAgentRegistry};

const UPDATE_RETRY_DELAY: Duration = Duration::from_secs(1);

#[cfg(test)]
#[path = "updates_coalesce_tests.rs"]
mod coalesce_tests;
#[cfg(test)]
#[path = "updates_replay_tests.rs"]
mod replay_tests;
#[cfg(test)]
#[path = "updates_terminal_tests.rs"]
mod terminal_tests;
#[cfg(test)]
#[path = "updates_tests.rs"]
mod tests;

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_update_task(
    registry: Weak<LiveAgentRegistry>,
    activated: oneshot::Receiver<LiveAgentAttachmentIdentity>,
    updates: mpsc::Receiver<ConversationUpdate>,
    recorder: Arc<dyn AgentUpdateRecorder>,
) -> AbortHandle {
    spawn_observed(registry, activated, updates, recorder).0
}

pub(super) fn spawn_observed(
    registry: Weak<LiveAgentRegistry>,
    activated: oneshot::Receiver<LiveAgentAttachmentIdentity>,
    mut updates: mpsc::Receiver<ConversationUpdate>,
    recorder: Arc<dyn AgentUpdateRecorder>,
) -> (AbortHandle, oneshot::Receiver<()>) {
    let authority = layer2_core::agent_ownership::execution_authority();
    let cleanup = registry.clone();
    let (finished, stopped) = oneshot::channel();
    let task = tokio::spawn(async move {
        let _finished = finished;
        let owner = authority.clone();
        let recording = crate::store::transaction_terminal::box_future(|| async move {
            let Ok(attachment) = activated.await else {
                return Ok(());
            };
            let mut assembly = AgentMessageAssembly::default();
            let restore = restore_assembly(
                recorder.as_ref(),
                &attachment.agent_id,
                attachment.runtime_generation,
                &mut assembly,
            );
            if owned(owner.as_ref(), restore).await?.is_ok() {
                let _budget_monitor =
                    super::budget::monitor(registry.clone(), attachment.clone(), recorder.clone());
                // A quiet receiver must not pin its owner's placement. The first
                // update re-enters the captured epoch before any write or ACK.
                while let Some(update) = updates.recv().await {
                    let batch = record_batch(
                        recorder.as_ref(),
                        &attachment.agent_id,
                        attachment.runtime_generation,
                        &mut assembly,
                        update,
                        &mut updates,
                        None,
                    );
                    if !matches!(owned(owner.as_ref(), batch).await?, Ok(true)) {
                        break;
                    }
                }
            }
            if let Some(registry) = registry.upgrade() {
                owned(owner.as_ref(), registry.connection_ended(attachment)).await?;
            }
            Ok::<_, OwnershipError>(())
        });
        match authority {
            Some(authority) => {
                // Normal completion already retires the exact recorder nonce.
                // Owner-wide cleanup is reserved for lost execution authority.
                let result = tokio::select! {
                    biased;
                    _ = authority.revoked() => Err(OwnershipError::Stale),
                    result = recording => result,
                };
                if result.is_err() {
                    if let Some(registry) = cleanup.upgrade() {
                        registry.detach_owner(&authority.token);
                    }
                }
            }
            None => {
                let _ = recording.await;
            }
        }
    });
    (task.abort_handle(), stopped)
}

async fn owned<F: std::future::Future>(
    owner: Option<&Arc<Authority>>,
    work: F,
) -> Result<F::Output, OwnershipError> {
    match owner {
        Some(owner) => owner.run(work).await,
        None => Ok(work.await),
    }
}

async fn record_batch(
    recorder: &dyn AgentUpdateRecorder,
    id: &AgentId,
    generation: u64,
    assembly: &mut AgentMessageAssembly,
    mut update: ConversationUpdate,
    updates: &mut mpsc::Receiver<ConversationUpdate>,
    mut opening: Option<(&str, &mut Option<uuid::Uuid>)>,
) -> Result<bool, AgentConversationError> {
    let mut pending = None;
    loop {
        if let Some((conversation, stream)) = &mut opening {
            let Some(source) = update.delivery_receipt().map(|receipt| &receipt.source) else {
                return Err(AgentConversationError::InvalidState(
                    "unidentified retained output",
                ));
            };
            let Ok(id) = uuid::Uuid::parse_str(&source.stream_id) else {
                return Err(AgentConversationError::InvalidState(
                    "invalid retained stream",
                ));
            };
            if source.native_conversation_id != *conversation
                || id.is_nil()
                || *stream.get_or_insert(id) != id
            {
                return Err(AgentConversationError::InvalidState(
                    "retained output identity changed",
                ));
            }
        }
        // Consume only already queued progress. The final frame still goes
        // through normal persistence and exact cumulative acknowledgement.
        let queued = if opening.is_none()
            && assembly.buffered_output().is_some()
            && matches!(
                update.delivery().effect,
                Some(ConversationUpdate::Said(
                    layer3_adapter::SessionUpdate::ToolCallUpdate(_)
                ))
            ) {
            updates.try_recv().ok()
        } else {
            None
        };
        if queued
            .as_ref()
            .is_some_and(|next| assembly.retain_queued_progress(generation, &update, next))
        {
            metrics::counter!("cma_agent_output_receipts_total", "outcome" => "buffered")
                .increment(1);
        } else {
            record_received(recorder, id, generation, assembly, update, &mut pending).await?;
        }
        if let Some(next) = queued {
            update = next;
            continue;
        }
        // Retain active work through the whole coalesced write and its ACK.
        let next = match assembly.output_flush_deadline() {
            Some(deadline) => tokio::select! {
                biased;
                _ = tokio::time::sleep_until(deadline) => {
                    flush_output(recorder, id, generation, assembly, &mut pending).await?;
                    return Ok(true);
                }
                update = updates.recv() => update,
            },
            None if pending.is_some() => updates.recv().await,
            None => return Ok(true),
        };
        // Leave uncommitted receipts unacknowledged for replay on disconnect.
        let Some(next) = next else { return Ok(false) };
        update = next;
    }
}

/// A full runtime journal cannot append handshake replies before AM commits
/// the retained prefix. Keep the pending receiver private until readback.
pub(in crate::sandbox) struct RetainedOutput<'a> {
    pub updates: &'a mut mpsc::Receiver<ConversationUpdate>,
    pub stream: &'a mut Option<uuid::Uuid>,
}

impl RetainedOutput<'_> {
    pub(in crate::sandbox) async fn while_opening<T>(
        self,
        opening: impl std::future::Future<Output = layer3_adapter::Result<T>>,
        recorder: &dyn AgentUpdateRecorder,
        target: &super::LiveAgentTarget,
    ) -> layer3_adapter::Result<T> {
        let mut assembly = AgentMessageAssembly::default();
        tokio::pin!(opening);
        loop {
            let update = tokio::select! {
                biased;
                result = &mut opening => return result,
                update = self.updates.recv() => match update {
                    Some(update) => update,
                    None => return opening.await,
                },
            };
            let batch = async {
                match record_batch(
                    recorder,
                    &target.agent_id,
                    target.runtime_generation,
                    &mut assembly,
                    update,
                    self.updates,
                    Some((&target.conversation_id, self.stream)),
                )
                .await
                {
                    Ok(true) => Ok(()),
                    _ => Err(layer3_adapter::AdapterError::Rejected(
                        "retained output could not be committed".into(),
                    )),
                }
            };
            tokio::pin!(batch);
            // An opener confirming tool bindings may hold the same writer.
            // Finish custody of the dequeued batch before handing off.
            tokio::select! {
                result = &mut opening => {
                    let channel = result?;
                    batch.await?;
                    return Ok(channel);
                }
                result = &mut batch => result?,
            }
        }
    }
}

async fn restore_assembly(
    recorder: &dyn AgentUpdateRecorder,
    agent_id: &AgentId,
    runtime_generation: u64,
    assembly: &mut AgentMessageAssembly,
) -> Result<(), AgentConversationError> {
    loop {
        match recorder
            .restore_assembly(agent_id, runtime_generation, assembly)
            .await
        {
            Ok(()) => return Ok(()),
            Err(AgentConversationError::Unavailable(detail)) => {
                tracing::warn!(agent_id = %agent_id, %detail, "agent checkpoint restoration is unavailable");
                tokio::time::sleep(UPDATE_RETRY_DELAY).await;
            }
            Err(error) => {
                tracing::error!(agent_id = %agent_id, %error, "agent checkpoint restoration stopped");
                return Err(error);
            }
        }
    }
}

async fn record_received(
    recorder: &dyn AgentUpdateRecorder,
    agent_id: &AgentId,
    runtime_generation: u64,
    assembly: &mut AgentMessageAssembly,
    update: ConversationUpdate,
    pending: &mut Option<layer3_adapter::RuntimeOutputReceipt>,
) -> Result<(), AgentConversationError> {
    let observation = TerminalObservation::dequeue(&update);
    if update.delivery_receipt().is_none() && pending.is_some() {
        let started = observation.as_ref().map(|trace| {
            trace.phase(Stage::PrefixFlushStarted, Outcome::Pending, None);
            tokio::time::Instant::now()
        });
        let result = flush_output(recorder, agent_id, runtime_generation, assembly, pending).await;
        if let Some(trace) = &observation {
            let outcome = result
                .as_ref()
                .err()
                .map_or(Outcome::Ok, conversation_result);
            trace.phase(Stage::PrefixFlushFinished, outcome, started);
        }
        result?;
    }

    process_update(
        recorder,
        agent_id,
        runtime_generation,
        assembly,
        update,
        pending,
        observation,
    )
    .await
}

async fn process_update(
    recorder: &dyn AgentUpdateRecorder,
    agent_id: &AgentId,
    runtime_generation: u64,
    assembly: &mut AgentMessageAssembly,
    update: ConversationUpdate,
    pending: &mut Option<layer3_adapter::RuntimeOutputReceipt>,
    mut observation: Option<TerminalObservation>,
) -> Result<(), AgentConversationError> {
    if let Some(trace) = &observation {
        trace.phase(Stage::TerminalRecordStarted, Outcome::Pending, None);
    }
    let receipt = update.delivery_receipt();
    loop {
        let attempt = recorder.record_output(
            agent_id,
            runtime_generation,
            assembly,
            &update,
            now_rfc3339(),
        );
        let recording = async {
            if receipt.is_some() {
                cma_core_store::agent_output_telemetry::observe(attempt).await
            } else {
                attempt.await
            }
        };
        let result = match &mut observation {
            Some(trace) => trace.record(recording).await,
            None => recording.await,
        };
        match result {
            Ok(result) => {
                let outcome = result.outcome;
                if outcome.appended.iter().any(|entry| matches!(&entry.kind,
                    layer2_core::sandbox::AgentLogKind::TurnFailed { failure, .. }
                        if failure.class == layer2_core::sandbox::store::AGENT_LOG_CAPACITY_FAILURE
                )) {
                    // The task is durably failed, but its refused output has not
                    // been recorded. Leave the native journal receipt unacked.
                    if let Some(trace) = &observation {
                        trace.finish(None, Some(&AgentConversationError::CapacityExceeded));
                    }
                    return Err(AgentConversationError::CapacityExceeded);
                }
                if let Some(trace) = &observation {
                    trace.finish(Some(&outcome), None);
                }
                if let Some(source) = result.committed {
                    acknowledge(&source, receipt, pending).await?;
                    metrics::counter!("cma_agent_output_receipts_total", "outcome" => "committed")
                        .increment(1);
                } else if let Some(receipt) = receipt {
                    metrics::counter!("cma_agent_output_receipts_total", "outcome" => "buffered")
                        .increment(1);
                    if pending
                        .as_ref()
                        .is_none_or(|last| last.source.cursor < receipt.source.cursor)
                    {
                        *pending = Some(receipt.clone());
                    }
                }
                return Ok(());
            }
            Err(AgentConversationError::Unavailable(detail)) => {
                if let Some(trace) = &mut observation {
                    trace.retry();
                }
                tracing::warn!(agent_id = %agent_id, %detail, "agent update persistence is unavailable");
                tokio::time::sleep(UPDATE_RETRY_DELAY).await;
            }
            Err(error) => {
                if let Some(trace) = &observation {
                    trace.finish(None, Some(&error));
                }
                tracing::error!(agent_id = %agent_id, %error, "agent update recorder stopped");
                return Err(error);
            }
        }
    }
}

async fn acknowledge(
    source: &layer3_adapter::RuntimeOutputSource,
    current: Option<&layer3_adapter::RuntimeOutputReceipt>,
    pending: &mut Option<layer3_adapter::RuntimeOutputReceipt>,
) -> Result<(), AgentConversationError> {
    let receipt = current
        .filter(|receipt| &receipt.source == source)
        .or_else(|| pending.as_ref().filter(|receipt| &receipt.source == source))
        .ok_or(AgentConversationError::InvalidState(
            "committed cursor has no matching delivery receipt",
        ))?;
    receipt
        .acknowledge()
        .await
        .map_err(|error| AgentConversationError::Unavailable(error.to_string()))?;
    if pending.as_ref().is_some_and(|receipt| {
        receipt.source.stream_id == source.stream_id && receipt.source.cursor <= source.cursor
    }) {
        *pending = None;
    }
    Ok(())
}

async fn flush_output(
    recorder: &dyn AgentUpdateRecorder,
    agent_id: &AgentId,
    runtime_generation: u64,
    assembly: &mut AgentMessageAssembly,
    pending: &mut Option<layer3_adapter::RuntimeOutputReceipt>,
) -> Result<(), AgentConversationError> {
    loop {
        match cma_core_store::agent_output_telemetry::observe(recorder.flush_output(
            agent_id,
            runtime_generation,
            assembly,
            now_rfc3339(),
        ))
        .await
        {
            Ok(Some(source)) => return acknowledge(&source, None, pending).await,
            Ok(None) => return Ok(()),
            Err(AgentConversationError::Unavailable(_)) => {
                tracing::warn!("quiet output checkpoint unavailable; retrying the same batch");
                tokio::time::sleep(UPDATE_RETRY_DELAY).await;
            }
            Err(error) => {
                tracing::error!("quiet output checkpoint refused; ending attachment");
                return Err(error);
            }
        }
    }
}

#[cfg(test)]
pub(crate) async fn record_update(
    recorder: &dyn AgentUpdateRecorder,
    agent_id: &AgentId,
    runtime_generation: u64,
    assembly: &mut AgentMessageAssembly,
    update: ConversationUpdate,
) -> Result<(), AgentConversationError> {
    process_update(
        recorder,
        agent_id,
        runtime_generation,
        assembly,
        update,
        &mut None,
        None,
    )
    .await
}
