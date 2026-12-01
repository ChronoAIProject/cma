use std::sync::{Arc, Weak};
use std::time::Duration;

use crate::telemetry::agent_output::terminal::{conversation_result, TerminalObservation};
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
        let recording = async move {
            let Ok(attachment) = activated.await else {
                return;
            };
            let mut assembly = AgentMessageAssembly::default();
            if restore_assembly(
                recorder.as_ref(),
                &attachment.agent_id,
                attachment.runtime_generation,
                &mut assembly,
            )
            .await
            .is_err()
            {
                if let Some(registry) = registry.upgrade() {
                    registry.connection_ended(attachment).await;
                }
                return;
            }
            let _budget_monitor =
                super::budget::monitor(registry.clone(), attachment.clone(), recorder.clone());
            let mut pending = None;
            loop {
                let update = match assembly.output_flush_deadline() {
                    Some(deadline) => tokio::select! {
                        biased;
                        _ = tokio::time::sleep_until(deadline) => {
                            if flush_output(recorder.as_ref(), &attachment.agent_id, attachment.runtime_generation, &mut assembly, &mut pending).await.is_err() { break; }
                            continue;
                        }
                        update = updates.recv() => update,
                    },
                    None => updates.recv().await,
                };
                let Some(update) = update else {
                    // Closing a connection leaves uncommitted receipts for replay; never ACK on drop.
                    break;
                };
                if record_received(
                    recorder.as_ref(),
                    &attachment.agent_id,
                    attachment.runtime_generation,
                    &mut assembly,
                    update,
                    &mut pending,
                )
                .await
                .is_err()
                {
                    break;
                }
            }
            if let Some(registry) = registry.upgrade() {
                registry.connection_ended(attachment).await;
            }
        };
        match authority {
            Some(authority) => {
                if authority.run(recording).await.is_ok() {
                    return;
                }
                if let Some(registry) = cleanup.upgrade() {
                    registry.detach_owner(&authority.token);
                }
            }
            None => recording.await,
        }
    });
    (task.abort_handle(), stopped)
}

#[cfg(test)]
#[tokio::test]
async fn completed_recorder_preserves_successor_with_same_owner() {
    use super::{LiveAgentConnectionLossHandler, LiveAgentTarget};
    use layer2_core::agent_ownership::{
        test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, PROTOCOL_VERSION,
    };
    use layer2_core::sandbox::AgentUpdateOutcome;
    use layer2_core::RuntimeCapabilities;
    use layer3_adapter::ConversationInputSender;
    use tokio::sync::Notify;

    #[derive(Default)]
    struct LossHandler {
        entered: Notify,
        release: Notify,
    }
    #[async_trait::async_trait]
    impl LiveAgentConnectionLossHandler for LossHandler {
        async fn connection_lost(&self, _: LiveAgentAttachmentIdentity) {
            self.entered.notify_one();
            self.release.notified().await;
        }
    }

    struct IdleRecorder;
    #[async_trait::async_trait]
    impl AgentUpdateRecorder for IdleRecorder {
        async fn record_update(
            &self,
            _: &AgentId,
            _: u64,
            _: &mut AgentMessageAssembly,
            _: &ConversationUpdate,
            _: String,
        ) -> Result<AgentUpdateOutcome, AgentConversationError> {
            panic!("the two attachments send no updates");
        }
    }

    let registry = Arc::new(LiveAgentRegistry::default());
    let handler = Arc::new(LossHandler::default());
    assert!(registry.install_connection_loss_handler(handler.clone()));
    let coordinator = OwnershipCoordinator::register(
        Arc::new(MemoryOwnershipStore::default()),
        Member {
            instance_id: "recorder-owner".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://owner.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        },
    )
    .await
    .unwrap();
    registry.install_ownership(coordinator.clone());
    let target = LiveAgentTarget {
        agent_id: AgentId("agt_recorder".into()),
        conversation_id: "original".into(),
        runtime_generation: 7,
    };
    let authority = coordinator
        .acquire(&target.agent_id)
        .await
        .unwrap()
        .unwrap();
    let attach = async |fence, updates| {
        authority
            .run(async {
                let attachment = registry
                    .attach(
                        target.agent_id.clone(),
                        target.conversation_id.clone(),
                        target.runtime_generation,
                        fence,
                        RuntimeCapabilities::default(),
                        ConversationInputSender::spawn(1, |_| async { Ok(()) }),
                        updates,
                        Arc::new(IdleRecorder),
                    )
                    .unwrap();
                registry.publish_and_activate(&attachment).unwrap();
            })
            .await
            .unwrap();
    };
    let (old_sender, old_updates) = mpsc::channel(1);
    attach(9, old_updates).await;
    let old_task = registry.lock().entries[&target.agent_id].task.clone();
    drop(old_sender);
    tokio::time::timeout(Duration::from_secs(5), handler.entered.notified())
        .await
        .unwrap();

    let (_successor_sender, successor_updates) = mpsc::channel(1);
    attach(10, successor_updates).await;
    assert!(registry.owned_target_is_recording(&target, &authority.token));

    handler.release.notify_one();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !old_task.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(registry.owned_target_is_recording(&target, &authority.token));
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
                crate::telemetry::agent_output::observe(attempt).await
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
        match crate::telemetry::agent_output::observe(recorder.flush_output(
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
