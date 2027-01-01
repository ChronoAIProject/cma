//! Drive native reads and durable acknowledgements on one attachment lifetime.

use futures_util::StreamExt as _;
use tokio_tungstenite::tungstenite::{Error, Message};

use super::ingress::{Ack, AckReceiver, BridgeSource, IncomingFrame};
use super::{
    gap_count, unframe, Bridge, LANE_CONVERSATION, LANE_CONVERSATION_GAP, LANE_RETAINED_OUTPUT,
};
use crate::hosted::update_relay::UpdateRelay;
use crate::ConversationUpdate;

pub(super) fn spawn(
    reader: impl std::ops::Deref<Target = Bridge> + Clone + Send + Sync + 'static,
    mut source: BridgeSource,
    reader_updates: UpdateRelay,
    acknowledged: AckReceiver,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ack_state = reader.output_ack_state().await;
        let mut output_activation = reader.output_activation().await;
        let mut output_drained = output_activation.is_none();
        // A rejected or lost native login must retire this connection so the
        // next receiver can replay uncommitted output and reauthenticate.
        let login_failed = async {
            if let Some(ready) = reader
                .subscription
                .as_ref()
                .and_then(|s| s.input_readiness())
            {
                if !matches!(
                    tokio::time::timeout(super::RETAINED_HISTORY_IDLE_DEADLINE, ready.check())
                        .await,
                    Ok(Ok(()))
                ) {
                    return;
                }
            }
            std::future::pending::<()>().await
        };
        tokio::pin!(login_failed);
        let mut acknowledged = Some(acknowledged);
        // JoinSet aborts its child if the reader is cancelled during delivery.
        // The ACK writer must progress independently even when dispatch owns the
        // shared sink while waiting for socket readiness.
        let mut ack_tasks = tokio::task::JoinSet::new();
        if reader_updates.bounded() {
            let reader = reader.clone();
            let state = ack_state.take();
            let mut acknowledgements = acknowledged.take().unwrap();
            ack_tasks.spawn(async move {
                while let Some(ack) = acknowledgements.recv().await {
                    if !acknowledge(&reader, ack, state.as_ref()).await {
                        return;
                    }
                }
            });
        }
        loop {
            let step = tokio::select! {
                biased;
                _ = reader.owner_revoked() => break,
                _ = &mut login_failed, if output_drained => break,
                _ = reader_updates.closed(), if reader_updates.bounded() => break,
                _ = ack_tasks.join_next(), if reader_updates.bounded() => break,
                activated = output_activated(&mut output_activation), if !output_drained => {
                    if !activated {
                        break;
                    }
                    ReaderStep::DrainOutput
                }
                frame = source.next() => match frame {
                    Some(frame) => ReaderStep::Frame(frame),
                    None => break,
                },
                Some(ack) = legacy_ack(&mut acknowledged) => ReaderStep::Ack(ack),
            };
            match step {
                ReaderStep::DrainOutput => {
                    if !run_bounded(
                        &reader_updates,
                        &mut ack_tasks,
                        drain_output(&reader, &reader_updates),
                    )
                    .await
                    {
                        break;
                    }
                    output_drained = true;
                }
                ReaderStep::Frame(frame) => {
                    if !run_bounded(
                        &reader_updates,
                        &mut ack_tasks,
                        dispatch(&reader, frame, &reader_updates),
                    )
                    .await
                    {
                        break;
                    }
                }
                ReaderStep::Ack(ack) => {
                    if !acknowledge(&reader, ack, ack_state.as_ref()).await {
                        break;
                    }
                }
            }
        }
        ack_tasks.shutdown().await;
        reader.finish().await;
    })
}

enum ReaderStep {
    DrainOutput,
    Frame(Result<IncomingFrame, Error>),
    Ack(Ack),
}

async fn run_bounded(
    updates: &UpdateRelay,
    ack_tasks: &mut tokio::task::JoinSet<()>,
    operation: impl std::future::Future<Output = bool>,
) -> bool {
    cma_sandbox_adapter::acp_reader::run_bounded(
        updates.bounded(),
        updates.closed(),
        ack_tasks,
        operation,
    )
    .await
}

impl cma_sandbox_adapter::acp_reader::ActivationReceiver
    for crate::ingress_budget::observation::DeliveryWatchReceiver<bool>
{
    fn take_latest(&mut self) -> bool {
        crate::ingress_budget::observation::DeliveryWatchReceiver::take_latest(self)
    }

    async fn changed(&mut self) -> bool {
        crate::ingress_budget::observation::DeliveryWatchReceiver::changed(self).await.is_ok()
    }
}

async fn output_activated(
    activation: &mut Option<crate::ingress_budget::observation::DeliveryWatchReceiver<bool>>,
) -> bool {
    cma_sandbox_adapter::acp_reader::activated(activation).await
}

async fn drain_output(reader: &Bridge, updates: &UpdateRelay) -> bool {
    with_diagnostics(reader, async {
        match reader.drain_queued_output(updates).await {
            Ok(()) => true,
            Err(error) => {
                tracing::error!(%error, "retained runtime output was rejected");
                false
            }
        }
    })
    .await
}

pub(super) async fn dispatch(
    reader: &Bridge,
    frame: Result<IncomingFrame, Error>,
    updates: &UpdateRelay,
) -> bool {
    with_diagnostics(reader, dispatch_inner(reader, frame, updates)).await
}

pub(super) async fn acknowledge(
    reader: &Bridge,
    ack: Ack,
    state: Option<&super::output::OutputAckState>,
) -> bool {
    with_diagnostics(reader, async {
        reader.acknowledge_output(ack, state).await.is_ok()
    })
    .await
}

async fn with_diagnostics(
    reader: &Bridge,
    operation: impl std::future::Future<Output = bool>,
) -> bool {
    use crate::ingress_budget::{diagnostic, IngressClass, IngressWorkScope};
    let Some(policy) = &reader.ingress else {
        return operation.await;
    };
    // Reader and ACK tasks do not inherit the opening caller's task locals.
    // Keep refusal/close diagnostics independent of exhausted data capacity.
    let plan = diagnostic::scope_entry_plan().expect("fixed diagnostic scope layout");
    let Ok(storage) = policy.admit(IngressClass::Control, plan) else {
        return false;
    };
    IngressWorkScope::new(storage)
        .initialize_owned(|| operation)
        .resolve_diagnostic_bool(policy, IngressClass::Control)
        .await
        .unwrap_or(false)
}

async fn dispatch_inner(
    reader: &Bridge,
    frame: Result<IncomingFrame, Error>,
    updates: &UpdateRelay,
) -> bool {
    let frame = match frame {
        Ok(frame) => frame,
        Err(error) => {
            tracing::warn!(%error, "conversation link read failed");
            return false;
        }
    };
    match &*frame {
        Message::Binary(bytes) => match unframe(bytes) {
            Some((LANE_CONVERSATION, payload)) => {
                if !cma_sandbox_adapter::acp_reader::legacy_lane(reader.output.is_some()) {
                    tracing::error!("negotiated runtime output arrived without a receipt");
                    return false;
                }
                if let Err(error) = reader.receive(payload, updates).await {
                    tracing::error!(%error, "runtime conversation was rejected");
                    return false;
                }
            }
            Some((LANE_RETAINED_OUTPUT, payload)) => {
                if let Err(error) = reader.receive_output(payload, updates).await {
                    tracing::error!(%error, "retained runtime output was rejected");
                    return false;
                }
            }
            Some((LANE_CONVERSATION_GAP, payload)) => {
                let frames = match &reader.json_pools {
                    Some(pools) => match pools.decode(payload) {
                        Ok(frame) => frame.get("frames").and_then(serde_json::Value::as_u64),
                        Err(_) => return false,
                    },
                    None => gap_count(payload),
                };
                if let Some(frames) = frames {
                    updates.send(ConversationUpdate::Lost { frames }).await;
                }
                if !cma_sandbox_adapter::acp_reader::legacy_lane(reader.output.is_some()) {
                    return false;
                }
            }
            _ => {}
        },
        Message::Close(_) => return false,
        Message::Text(_) => {
            tracing::debug!("text frame ignored after Ready declaration");
        }
        _ => {}
    }
    true
}

async fn legacy_ack(receiver: &mut Option<AckReceiver>) -> Option<Ack> {
    match receiver {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
#[path = "acp_reader_control_tests.rs"]
mod control_tests;

#[cfg(test)]
#[path = "acp_reader_progress_tests.rs"]
mod progress_tests;
