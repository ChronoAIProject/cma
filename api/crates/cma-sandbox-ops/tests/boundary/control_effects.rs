use std::{
    cell::Cell,
    future::{pending, poll_fn, ready},
    time::Duration,
};

use cma_operation_runner::fenced_timeout::{
    delete_agent_rules::DeletePurgeFailure,
    stop_agent_rules::{StopDispatch, StopReply},
};
use cma_sandbox_ops::agent_worker::control_effects::{
    dispatch_timed_agent_delete, dispatch_timed_agent_stop,
};
use layer3_adapter::AdapterError;
use tokio::time::Instant;

#[tokio::test(start_paused = true)]
async fn numbered_stop_delete_preserve_provider_replies() {
    let budget = Duration::from_millis(11);
    let loss = dispatch_timed_agent_stop::<u64, _>(
        budget,
        ready(()),
        poll_fn(|_| panic!("the provider was polled after custody loss")),
    )
    .await;
    assert!(matches!(loss, StopDispatch::CustodyLost));

    let accepted = dispatch_timed_agent_stop(budget, pending::<()>(), ready(Ok(61))).await;
    assert!(matches!(
        accepted,
        StopDispatch::Reply(StopReply::Accepted(61))
    ));
    assert!(matches!(
        dispatch_timed_agent_delete(budget, ready(Ok(47))).await,
        Ok(Some(47))
    ));

    for error in super::receiver_incarnation::all_adapter_errors() {
        let stop =
            dispatch_timed_agent_stop::<u64, _>(budget, pending::<()>(), ready(Err(error.clone())))
                .await;
        let delete = dispatch_timed_agent_delete::<u64>(budget, ready(Err(error.clone()))).await;
        match error {
            AdapterError::StaleFence { .. } => {
                assert!(matches!(stop, StopDispatch::Reply(StopReply::StaleFence)));
                assert!(matches!(delete, Err(DeletePurgeFailure::StaleFence)));
            }
            AdapterError::AccessRevoked => {
                assert!(matches!(
                    stop,
                    StopDispatch::Reply(StopReply::AccessRevoked)
                ));
                assert!(matches!(delete, Err(DeletePurgeFailure::AccessRevoked)));
            }
            error => {
                assert!(
                    matches!(stop, StopDispatch::Reply(StopReply::Failed(actual)) if actual == error)
                );
                assert!(
                    matches!(delete, Err(DeletePurgeFailure::Retryable(actual)) if actual == error)
                );
            }
        }
    }

    let started = Instant::now();
    let stop = dispatch_timed_agent_stop::<u64, _>(budget, pending::<()>(), pending()).await;
    assert!(matches!(stop, StopDispatch::Reply(StopReply::TimedOut)));
    assert_eq!(Instant::now() - started, budget);
    let started = Instant::now();
    assert!(matches!(
        dispatch_timed_agent_delete::<u64>(budget, pending()).await,
        Ok(None)
    ));
    assert_eq!(Instant::now() - started, budget);
}

#[tokio::test(start_paused = true)]
async fn numbered_stop_custody_wins_after_dispatch_starts() {
    let started = Instant::now();
    let until_loss = Duration::from_millis(5);
    let dispatched = Cell::new(false);
    let result = dispatch_timed_agent_stop(
        Duration::from_millis(11),
        async {
            tokio::time::sleep(until_loss).await;
            assert!(dispatched.get());
        },
        async {
            dispatched.set(true);
            tokio::time::sleep(until_loss).await;
            Ok(61)
        },
    )
    .await;
    assert!(matches!(result, StopDispatch::CustodyLost));
    assert_eq!(Instant::now() - started, until_loss);
}
