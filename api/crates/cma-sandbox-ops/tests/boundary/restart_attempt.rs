use cma_sandbox_ops::agent_worker::restart_attempt_rules::{
    restart_dispatch_route, RestartDispatch,
};

#[test]
fn pinned_restart_requires_a_clock_before_cutoff() {
    assert!(matches!(
        restart_dispatch_route::<_, &str>(Some("original request"), Ok(10), 11),
        Ok(RestartDispatch::Proceed {
            request: "original request",
            sampled_at_ms: 10
        })
    ));
    assert!(matches!(
        restart_dispatch_route::<&str, &str>(None, Ok(10), 11),
        Ok(RestartDispatch::Superseded)
    ));
    for pin in [None, Some("original request")] {
        for now in [11, 12] {
            assert!(matches!(
                restart_dispatch_route::<_, &str>(pin, Ok(now), 11),
                Ok(RestartDispatch::Rollback)
            ));
        }
        assert!(matches!(
            restart_dispatch_route(pin, Err("clock unavailable"), 11),
            Err("clock unavailable")
        ));
    }
}

#[tokio::test]
async fn restart_observes_timer_custody_and_provider_in_order() {
    use cma_operation_runner::fenced_timeout::restart_agent_rules::CustodyLoss;
    use cma_sandbox_ops::agent_worker::restart_attempt::{select_restart_attempt, RestartAttempt};
    use layer3_adapter::AdapterError;
    use std::future::{pending, poll_fn, ready};

    let first = select_restart_attempt::<u64>(
        ready(()),
        poll_fn(|_| panic!("custody polled after the deadline")),
        poll_fn(|_| panic!("Restart provider polled after the deadline")),
    )
    .await;
    assert!(matches!(first, RestartAttempt::TimerElapsed));

    let second = select_restart_attempt::<u64>(
        pending(),
        ready(CustodyLoss::Withdrawn),
        poll_fn(|_| panic!("Restart provider polled after custody withdrawal")),
    )
    .await;
    assert!(matches!(
        second,
        RestartAttempt::CustodyLost(CustodyLoss::Withdrawn)
    ));

    let provider =
        select_restart_attempt(pending(), pending(), ready(Ok("original receipt"))).await;
    assert!(matches!(
        provider,
        RestartAttempt::Provider(Ok("original receipt"))
    ));

    let error = AdapterError::Rejected("original provider refusal".into());
    let provider =
        select_restart_attempt::<u64>(pending(), pending(), ready(Err(error.clone()))).await;
    assert!(matches!(provider, RestartAttempt::Provider(Err(observed)) if observed == error));
}
