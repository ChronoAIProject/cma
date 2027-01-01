//! Keep the bounded acknowledgement worker and consumer in the same cancellation domain.
use std::future::Future;

// formal: blocked — Preserve the original transport, sink and ACK race. | Tokio select | In legacy mode poll only transport. In bounded mode lose on either closed sink or terminated ACK writer, cancelling the uncompleted operation. | acp_evidence_tests::reader_ends_with_either_owner
pub async fn run_bounded(
    bounded: bool,
    closed: impl Future<Output = ()>,
    ack_tasks: &mut tokio::task::JoinSet<()>,
    operation: impl Future<Output = bool>,
) -> bool {
    if !bounded {
        return operation.await;
    }
    tokio::pin!(operation);
    tokio::select! {
        _ = closed => false,
        _ = ack_tasks.join_next() => false,
        result = &mut operation => result,
    }
}

// formal: blocked — Legacy conversation frames are allowed only before retained delivery is negotiated. | WebSocket frame | The receiver observes the state at the incoming message and drops the connection on a lane mismatch. | acp_evidence_tests::activation_consumes_one_latch_or_fails_on_close
pub fn legacy_lane(retained: bool) -> bool {
    !retained
}

/// The original activation receiver retains its state across each notification.
pub trait ActivationReceiver: Send {
    fn take_latest(&mut self) -> bool;
    fn changed(&mut self) -> impl Future<Output = bool> + Send + '_;
}

// formal: blocked — Stay pending for the legacy stream, otherwise deliver a latched signal and fail closed on the first dropped owner. | Owned transport watch | Keep activation in the original read loop and preserve the closed receiver branch. | acp_evidence_tests::activation_consumes_one_latch_or_fails_on_close
pub async fn activated<W: ActivationReceiver>(receiver: &mut Option<W>) -> bool {
    let Some(activation) = receiver else {
        return std::future::pending().await;
    };
    if activation.take_latest() {
        return true;
    }
    loop {
        if !activation.changed().await {
            return false;
        }
        if activation.take_latest() {
            return true;
        }
    }
}

impl ActivationReceiver
    for cma_sandbox_contract::ingress_budget::observation::DeliveryWatchReceiver<bool>
{
    // formal: no decision — Forward the original watch value through the retained receiver.
    fn take_latest(&mut self) -> bool {
        cma_sandbox_contract::ingress_budget::observation::DeliveryWatchReceiver::take_latest(self)
    }

    // formal: blocked — Await the original activation notification. | Tokio watch receiver | Report only a live notification and preserve the closed-owner result. | acp_evidence_tests::activation_consumes_one_latch_or_fails_on_close
    async fn changed(&mut self) -> bool {
        cma_sandbox_contract::ingress_budget::observation::DeliveryWatchReceiver::changed(self).await.is_ok()
    }
}
