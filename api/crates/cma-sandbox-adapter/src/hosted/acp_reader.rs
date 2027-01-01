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

// formal: blocked — Stay pending for the legacy stream, otherwise deliver a latched signal and fail closed on the first dropped owner. | Owned transport watch | Keep activation in the original read loop and preserve the closed receiver branch. | acp_evidence_tests::activation_consumes_one_latch_or_fails_on_close
pub async fn activated<W>(
    receiver: &mut Option<W>,
    take: impl Fn(&mut W) -> bool,
    mut changed: impl AsyncFnMut(&mut W) -> bool,
) -> bool {
    let Some(activation) = receiver else {
        return std::future::pending().await;
    };
    if take(activation) {
        return true;
    }
    loop {
        if !changed(activation).await {
            return false;
        }
        if take(activation) {
            return true;
        }
    }
}
