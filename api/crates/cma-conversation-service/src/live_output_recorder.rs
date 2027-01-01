use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Weak};
use std::time::Duration;

use crate::live_agent_registry::{LiveAgentRegistry, LiveAgentTarget, RegistryHost};
use crate::live_budget_stop::BudgetMonitor;
use crate::live_recovery::LiveAgentAttachmentIdentity;
use crate::output_receipt_rules::{
    clears_acknowledged_output, flush_before_untracked, keeps_newest_output, output_receipt_choice,
    output_batch_commit, output_batch_completed, output_store_action,
    output_wait, poll_queued_progress, recording_scope, retained_output_stream, OutputCommit, OutputSource,
    OutputStoreAction, OutputStoreError, OutputWait,
    ReceiptChoice, RecordingScope, RetainedOutputStream,
};
use layer2_core::agent_ownership::{Authority, OwnershipError};
use layer2_core::sandbox::{
    AgentConversationError, AgentMessageAssembly, AgentRuntimeInputError as AdapterError,
    AgentRuntimeOutputReceipt as RuntimeOutputReceipt, AgentRuntimeOutputSource as RuntimeOutputSource,
    AgentRuntimeSessionUpdate as SessionUpdate, AgentRuntimeUpdate as ConversationUpdate,
    AgentUpdateOutcome, AgentUpdateRecorder,
};
use layer2_core::{now_rfc3339, AgentId};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio::time::Instant;

#[doc(hidden)]
pub const UPDATE_RETRY_DELAY: Duration = Duration::from_secs(1);

/// Native budget and telemetry effects used by the recorder.
pub trait OutputRecorderHost: RegistryHost {
    type Observation: OutputObservation;

    fn monitor_budget(
        registry: Weak<LiveAgentRegistry<Self>>,
        attachment: LiveAgentAttachmentIdentity,
        recorder: Arc<dyn AgentUpdateRecorder>,
    ) -> BudgetMonitor;

    fn observe_output<T: Send>(
        future: impl Future<Output = Result<T, AgentConversationError>> + Send,
    ) -> impl Future<Output = Result<T, AgentConversationError>> + Send;
}

pub trait OutputObservation: Sized + Send {
    fn dequeue(update: &ConversationUpdate) -> Option<Self>;
    fn prefix_flush_started(&self) -> Instant;
    fn prefix_flush_finished(&self, result: &Result<(), AgentConversationError>, started: Instant);
    fn terminal_record_started(&self);
    fn record<T: Send>(
        &mut self,
        future: impl Future<Output = T> + Send,
    ) -> impl Future<Output = T> + Send;
    fn retry(&mut self);
    fn finish(&self, outcome: Option<&AgentUpdateOutcome>, error: Option<&AgentConversationError>);
}

#[allow(clippy::too_many_arguments)]
// formal: no decision — Return the abort handle for the original recorder task.
pub fn spawn_update_task<Host: OutputRecorderHost>(
    registry: Weak<LiveAgentRegistry<Host>>,
    activated: oneshot::Receiver<LiveAgentAttachmentIdentity>,
    updates: mpsc::Receiver<ConversationUpdate>,
    recorder: Arc<dyn AgentUpdateRecorder>,
) -> AbortHandle {
    spawn_observed(registry, activated, updates, recorder).0
}

// formal: core — Preserve the original owner, activation, batch continuation and cleanup order. | output_receipt_rules::output_batch_completed
pub fn spawn_observed<Host: OutputRecorderHost>(
    registry: Weak<LiveAgentRegistry<Host>>,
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
        let recording = box_recording_future(|| async move {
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
                    Host::monitor_budget(registry.clone(), attachment.clone(), recorder.clone());
                // A quiet receiver must not pin its owner's placement. The first
                // update re-enters the captured epoch before any write or ACK.
                while let Some(update) = updates.recv().await {
                    let batch = record_batch::<Host>(
                        recorder.as_ref(),
                        &attachment.agent_id,
                        attachment.runtime_generation,
                        &mut assembly,
                        update,
                        &mut updates,
                        None,
                    );
                    if !output_batch_completed(owned(owner.as_ref(), batch).await?) {
                        break;
                    }
                }
            }
            if let Some(registry) = registry.upgrade() {
                owned(owner.as_ref(), registry.connection_ended(attachment)).await?;
            }
            Ok::<_, OwnershipError>(())
        });
        match recording_scope(authority) {
            RecordingScope::Scoped(authority) => {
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
            RecordingScope::Unscoped => {
                let _ = recording.await;
            }
        }
    });
    (task.abort_handle(), stopped)
}

#[inline(never)]
// formal: no decision — Pin the original recording future in one heap allocation.
fn box_recording_future<F: Future>(make: impl FnOnce() -> F) -> Pin<Box<F>> {
    Box::pin(make())
}

// formal: core — Run through the original captured owner when present and otherwise await the same future. | output_receipt_rules::recording_scope
async fn owned<F: std::future::Future>(
    owner: Option<&Arc<Authority>>,
    work: F,
) -> Result<F::Output, OwnershipError> {
    match recording_scope(owner) {
        RecordingScope::Scoped(owner) => owner.run(work).await,
        RecordingScope::Unscoped => Ok(work.await),
    }
}

// formal: core — Keep stream identity, queued coalescing and the original flush deadline. | output_receipt_rules::retained_output_stream
async fn record_batch<Host: OutputRecorderHost>(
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
            match retained_output_stream(
                conversation,
                &source.native_conversation_id,
                id.as_u128(),
                stream.as_ref().map(uuid::Uuid::as_u128),
            ) {
                RetainedOutputStream::Remember => **stream = Some(id),
                RetainedOutputStream::Continue => {}
                RetainedOutputStream::Refuse => {
                    return Err(AgentConversationError::InvalidState(
                        "retained output identity changed",
                    ));
                }
            }
        }
        // Consume only already queued progress. The final frame still goes
        // through normal persistence and exact cumulative acknowledgement.
        let queued = if poll_queued_progress(
            opening.is_some(),
            || assembly.buffered_output().is_some(),
            || matches!(
                update.delivery().effect,
                Some(ConversationUpdate::Said(
                    SessionUpdate::ToolCallUpdate(_)
                ))
            ),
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
            record_received::<Host>(recorder, id, generation, assembly, update, &mut pending).await?;
        }
        if let Some(next) = queued {
            update = next;
            continue;
        }
        // Retain active work through the whole coalesced write and its ACK.
        let next = match output_wait(assembly.output_flush_deadline(), pending.is_some()) {
            OutputWait::FlushAt(deadline) => tokio::select! {
                biased;
                _ = tokio::time::sleep_until(deadline) => {
                    flush_output::<Host>(recorder, id, generation, assembly, &mut pending).await?;
                    return Ok(true);
                }
                update = updates.recv() => update,
            },
            OutputWait::Receive => updates.recv().await,
            OutputWait::Complete => return Ok(true),
        };
        // Leave uncommitted receipts unacknowledged for replay on disconnect.
        let Some(next) = next else { return Ok(false) };
        update = next;
    }
}

/// A full runtime journal cannot append handshake replies before AM commits
/// the retained prefix. Keep the pending receiver private until readback.
pub struct RetainedOutput<'a> {
    pub updates: &'a mut mpsc::Receiver<ConversationUpdate>,
    pub stream: &'a mut Option<uuid::Uuid>,
}

impl RetainedOutput<'_> {
    // formal: core — Drain the original batch before returning the opened channel. | output_receipt_rules::output_batch_completed
    pub async fn while_opening<T, Host: OutputRecorderHost>(
        self,
        opening: impl Future<Output = Result<T, AdapterError>>,
        recorder: &dyn AgentUpdateRecorder,
        target: &LiveAgentTarget,
    ) -> Result<T, AdapterError> {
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
                if output_batch_completed(record_batch::<Host>(
                    recorder,
                    &target.agent_id,
                    target.runtime_generation,
                    &mut assembly,
                    update,
                    self.updates,
                    Some((&target.conversation_id, self.stream)),
                )
                .await) {
                    Ok(())
                } else {
                    Err(AdapterError::Rejected("retained output could not be committed".into()))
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

// formal: core — Retry the original restore only on Store Unavailable. | output_receipt_rules::output_store_action
async fn restore_assembly(
    recorder: &dyn AgentUpdateRecorder,
    agent_id: &AgentId,
    runtime_generation: u64,
    assembly: &mut AgentMessageAssembly,
) -> Result<(), AgentConversationError> {
    loop {
        let restored = recorder.restore_assembly(agent_id, runtime_generation, assembly).await;
        match project_store_action(&restored) {
            OutputStoreAction::Use(()) => return Ok(()),
            OutputStoreAction::Retry(detail) => {
                tracing::warn!(agent_id = %agent_id, %detail, "agent checkpoint restoration is unavailable");
                tokio::time::sleep(UPDATE_RETRY_DELAY).await;
            }
            OutputStoreAction::Refuse(error) => {
                tracing::error!(agent_id = %agent_id, %error, "agent checkpoint restoration stopped");
                return restored;
            }
        }
    }
}

#[doc(hidden)]
// formal: core — Use the checked pending-receipt prefix flush before recording the untracked update. | output_receipt_rules::flush_before_untracked
pub async fn record_received<Host: OutputRecorderHost>(
    recorder: &dyn AgentUpdateRecorder,
    agent_id: &AgentId,
    runtime_generation: u64,
    assembly: &mut AgentMessageAssembly,
    update: ConversationUpdate,
    pending: &mut Option<RuntimeOutputReceipt>,
) -> Result<(), AgentConversationError> {
    let observation = Host::Observation::dequeue(&update);
    if flush_before_untracked(update.delivery_receipt().is_some(), pending.is_some()) {
        let started = observation.as_ref().map(OutputObservation::prefix_flush_started);
        let result = flush_output::<Host>(recorder, agent_id, runtime_generation, assembly, pending).await;
        if let Some((trace, started)) = observation.as_ref().zip(started) {
            trace.prefix_flush_finished(&result, started);
        }
        result?;
    }

    process_update::<Host>(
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

#[doc(hidden)]
// formal: core — Keep capacity refusal before acknowledgement and choose the exact committed or buffered receipt. | output_receipt_rules::output_batch_commit
pub async fn process_update<Host: OutputRecorderHost>(
    recorder: &dyn AgentUpdateRecorder,
    agent_id: &AgentId,
    runtime_generation: u64,
    assembly: &mut AgentMessageAssembly,
    update: ConversationUpdate,
    pending: &mut Option<RuntimeOutputReceipt>,
    mut observation: Option<Host::Observation>,
) -> Result<(), AgentConversationError> {
    if let Some(trace) = &observation {
        trace.terminal_record_started();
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
                Host::observe_output(attempt).await
            } else {
                attempt.await
            }
        };
        let result = match &mut observation {
            Some(trace) => trace.record(recording).await,
            None => recording.await,
        };
        match project_store_action(&result) {
            OutputStoreAction::Use(result) => {
                let outcome = &result.outcome;
                let appended: Vec<_> = outcome
                    .appended
                    .iter()
                    .map(|entry| match &entry.kind {
                        layer2_core::sandbox::AgentLogKind::TurnFailed { failure, .. } => {
                            Some(failure.class.as_str())
                        }
                        _ => None,
                    })
                    .collect();
                let commit = output_batch_commit(
                    &appended,
                    layer2_core::sandbox::store::AGENT_LOG_CAPACITY_FAILURE,
                    result.committed.as_ref(),
                    receipt,
                );
                if let Some(trace) = &observation {
                    match &commit {
                        OutputCommit::CapacityExceeded => {
                            trace.finish(None, Some(&AgentConversationError::CapacityExceeded));
                        }
                        _ => trace.finish(Some(outcome), None),
                    }
                }
                match commit {
                    OutputCommit::CapacityExceeded => {
                        // Capacity ends the turn while the original receipt stays unacknowledged.
                        return Err(AgentConversationError::CapacityExceeded);
                    }
                    OutputCommit::Acknowledge(source) => {
                        acknowledge(source, receipt, pending).await?;
                        metrics::counter!("cma_agent_output_receipts_total", "outcome" => "committed")
                            .increment(1);
                    }
                    OutputCommit::Buffer(receipt) => {
                        metrics::counter!("cma_agent_output_receipts_total", "outcome" => "buffered")
                            .increment(1);
                        if keeps_newest_output(
                            pending.as_ref().map(|last| last.source.cursor),
                            receipt.source.cursor,
                        ) {
                            *pending = Some(receipt.clone());
                        }
                    }
                    OutputCommit::Complete => {}
                }
                return Ok(());
            }
            OutputStoreAction::Retry(detail) => {
                if let Some(trace) = &mut observation {
                    trace.retry();
                }
                tracing::warn!(agent_id = %agent_id, %detail, "agent update persistence is unavailable");
                tokio::time::sleep(UPDATE_RETRY_DELAY).await;
            }
            OutputStoreAction::Refuse(error) => {
                if let Some(trace) = &observation {
                    trace.finish(None, Some(error));
                }
                tracing::error!(agent_id = %agent_id, %error, "agent update recorder stopped");
                return result.map(|_| ());
            }
        }
    }
}

#[doc(hidden)]
// formal: core — Acknowledge the exact selected receipt and clear only its stream through the committed cursor. | output_receipt_rules::output_receipt_choice
pub async fn acknowledge(
    source: &RuntimeOutputSource,
    current: Option<&RuntimeOutputReceipt>,
    pending: &mut Option<RuntimeOutputReceipt>,
) -> Result<(), AgentConversationError> {
    let pending_receipt = pending.as_ref();
    let committed = runtime_output_source(source);
    let choice = output_receipt_choice(
        committed,
        current.map(|receipt| runtime_output_source(&receipt.source)),
        pending_receipt.map(|receipt| runtime_output_source(&receipt.source)),
    );
    let receipt = match (choice, current, pending_receipt) {
        (ReceiptChoice::Current, Some(receipt), _) | (ReceiptChoice::Pending, _, Some(receipt)) => receipt,
        _ => {
            return Err(AgentConversationError::InvalidState(
                "committed cursor has no matching delivery receipt",
            ));
        }
    };
    receipt
        .acknowledge()
        .await
        .map_err(|error| AgentConversationError::Unavailable(error.to_string()))?;
    if clears_acknowledged_output(
        committed,
        pending.as_ref().map(|receipt| runtime_output_source(&receipt.source)),
    ) {
        *pending = None;
    }
    Ok(())
}

// formal: no decision — Borrow the original stream, cursor, native conversation and digest.
fn runtime_output_source(source: &RuntimeOutputSource) -> OutputSource<'_> {
    OutputSource {
        stream: &source.stream_id,
        cursor: source.cursor,
        conversation: &source.native_conversation_id,
        digest: &source.payload_sha256,
    }
}

#[doc(hidden)]
// formal: core — Keep the original flush retry and exact committed source. | output_receipt_rules::output_store_action
pub async fn flush_output<Host: OutputRecorderHost>(
    recorder: &dyn AgentUpdateRecorder,
    agent_id: &AgentId,
    runtime_generation: u64,
    assembly: &mut AgentMessageAssembly,
    pending: &mut Option<RuntimeOutputReceipt>,
) -> Result<(), AgentConversationError> {
    loop {
        let flushed = Host::observe_output(recorder.flush_output(
            agent_id,
            runtime_generation,
            assembly,
            now_rfc3339(),
        ))
        .await;
        match project_store_action(&flushed) {
            OutputStoreAction::Use(Some(source)) => return acknowledge(source, None, pending).await,
            OutputStoreAction::Use(None) => return Ok(()),
            OutputStoreAction::Retry(_) => {
                tracing::warn!("quiet output checkpoint unavailable; retrying the same batch");
                tokio::time::sleep(UPDATE_RETRY_DELAY).await;
            }
            OutputStoreAction::Refuse(_) => {
                tracing::error!("quiet output checkpoint refused; ending attachment");
                return flushed.map(|_| ());
            }
        }
    }
}


// formal: blocked — Keep the original Layer 2 Store variant and exact detail in the checked retry selection. | Layer 2 AgentConversationError | The Store result selects the foreign projection before output_store_action. | live_output_recorder::store_action_retains_every_raw_result
fn project_store_action<T>(
    result: &Result<T, AgentConversationError>,
) -> OutputStoreAction<'_, &T, &AgentConversationError> {
    let observed = match result {
        Ok(value) => Ok(value),
        Err(AgentConversationError::Unavailable(detail)) => Err(OutputStoreError::Unavailable(detail)),
        Err(error) => Err(OutputStoreError::Refused(error)),
    };
    output_store_action(observed)
}

#[test]
fn store_action_retains_every_raw_result() {
    let ok = Ok(17u64);
    assert_eq!(project_store_action(&ok), OutputStoreAction::Use(&17));

    let unavailable = Err::<u64, _>(AgentConversationError::Unavailable("retry detail 29".into()));
    assert_eq!(
        project_store_action(&unavailable),
        OutputStoreAction::Retry("retry detail 29"),
    );

    for error in [
        AgentConversationError::NotFound,
        AgentConversationError::StaleGeneration,
        AgentConversationError::InvalidState("invalid state 31"),
        AgentConversationError::Corrupt("corrupt detail 37".into()),
        AgentConversationError::ReopenOutputDiscontinuity,
        AgentConversationError::CapacityExceeded,
    ] {
        let result = Err::<u64, _>(error.clone());
        assert_eq!(project_store_action(&result), OutputStoreAction::Refuse(&error));
    }
}
