//! Execute a finite set of predeclared ordinary operations on the synthetic lane.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the live 8.2-2 workload driver is not yet wired into qualify"
    )
)]
use std::{collections::BTreeSet, future::Future, sync::Arc, time::Duration};
use tokio::{
    task::JoinSet,
    time::{sleep_until, timeout_at, Instant},
};

use super::{mixed::CLIENTS, present, require, CheckError, Checked};

#[derive(Debug)]
pub(crate) struct PlannedAttempt<T> {
    pub(crate) id: String,
    pub(crate) scheduled_at: Duration,
    pub(crate) request: T,
}

#[cfg_attr(
    test,
    expect(dead_code, reason = "tests assert timing and outcomes, not identities")
)]
#[derive(Debug)]
pub(crate) struct AttemptObservation<R> {
    pub(crate) id: String,
    pub(crate) scheduled_at: Duration,
    pub(crate) dispatched_at: Option<Duration>,
    pub(crate) completed_at: Option<Duration>,
    pub(crate) outcome: AttemptOutcome<R>,
}

#[derive(Debug)]
pub(crate) enum AttemptOutcome<R> {
    Finished(R),
    TimedOut,
    WindowClosed,
}

#[derive(Debug)]
pub(crate) struct WorkloadObservation<R> {
    pub(crate) window_elapsed: Duration,
    pub(crate) clients: Vec<Vec<AttemptObservation<R>>>,
}

/// The caller supplies approved synthetic work and the ordinary operation
/// adapter. Keep one in-flight request per client and retain every plan entry,
/// including work that misses the window. The adapter records the actual
/// serving process, response, and durable receipt in its result.
pub(crate) async fn execute<T, R, Dispatch, Request>(
    clients: Vec<Vec<PlannedAttempt<T>>>,
    duration: Duration,
    dispatch: Dispatch,
) -> Checked<WorkloadObservation<R>>
where
    T: Send + 'static,
    R: Send + 'static,
    Dispatch: Fn(T) -> Request + Send + Sync + 'static,
    Request: Future<Output = R> + Send + 'static,
{
    require(
        clients.len() == CLIENTS && !duration.is_zero(),
        "invalid_workload_plan",
    )?;
    let mut ids = BTreeSet::new();
    for client in &clients {
        require(
            !client.is_empty()
                && client
                    .windows(2)
                    .all(|pair| pair[0].scheduled_at <= pair[1].scheduled_at),
            "invalid_workload_client_schedule",
        )?;
        for attempt in client {
            require(
                !attempt.id.is_empty()
                    && ids.insert(attempt.id.as_str())
                    && attempt.scheduled_at < duration,
                "invalid_workload_attempt_scope",
            )?;
        }
    }
    let dispatch = Arc::new(dispatch);
    let start = Instant::now();
    let end = present(start.checked_add(duration), "workload_deadline_overflow")?;
    let mut workers = JoinSet::new();
    for (client, attempts) in clients.into_iter().enumerate() {
        let dispatch = Arc::clone(&dispatch);
        workers.spawn(async move {
            let observations = run_client(attempts, start, end, dispatch).await;
            (client, observations)
        });
    }
    let mut observed = Vec::with_capacity(CLIENTS);
    while let Some(joined) = workers.join_next().await {
        observed.push(joined.map_err(|_| CheckError::Blocked("workload_client_interrupted"))?);
    }
    sleep_until(end).await;
    observed.sort_unstable_by_key(|(client, _)| *client);
    Ok(WorkloadObservation {
        window_elapsed: start.elapsed(),
        clients: observed.into_iter().map(|(_, attempts)| attempts).collect(),
    })
}

async fn run_client<T, R, Dispatch, Request>(
    attempts: Vec<PlannedAttempt<T>>,
    start: Instant,
    end: Instant,
    dispatch: Arc<Dispatch>,
) -> Vec<AttemptObservation<R>>
where
    Dispatch: Fn(T) -> Request,
    Request: Future<Output = R>,
{
    let mut observations = Vec::with_capacity(attempts.len());
    for attempt in attempts {
        sleep_until(start + attempt.scheduled_at).await;
        let mut observation = AttemptObservation {
            id: attempt.id,
            scheduled_at: attempt.scheduled_at,
            dispatched_at: None,
            completed_at: None,
            outcome: AttemptOutcome::WindowClosed,
        };
        if Instant::now() < end {
            observation.dispatched_at = Some(start.elapsed());
            let outcome = match timeout_at(end, dispatch(attempt.request)).await {
                Ok(result) => AttemptOutcome::Finished(result),
                Err(_) => AttemptOutcome::TimedOut,
            };
            observation.completed_at = Some(start.elapsed());
            observation.outcome = outcome;
        }
        observations.push(observation);
    }
    observations
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    };
    use tokio::sync::Barrier;

    #[tokio::test]
    async fn workload_keeps_fifty_clients_and_one_inflight_attempt_per_client() {
        let clients = (0..CLIENTS)
            .map(|client| {
                (0..2)
                    .map(|attempt| PlannedAttempt {
                        id: format!("client-{client}-attempt-{attempt}"),
                        scheduled_at: Duration::ZERO,
                        request: (client, attempt),
                    })
                    .collect()
            })
            .collect();
        let barrier = Arc::new(Barrier::new(CLIENTS));
        let concurrent = Arc::new(AtomicUsize::new(0));
        let orders = Arc::new(Mutex::new(vec![Vec::new(); CLIENTS]));
        let outside = Arc::clone(&orders);
        let observed = execute(clients, Duration::from_secs(1), move |(client, attempt)| {
            let barrier = Arc::clone(&barrier);
            let concurrent = Arc::clone(&concurrent);
            let orders = Arc::clone(&orders);
            async move {
                let _ = concurrent.fetch_add(1, Ordering::SeqCst);
                barrier.wait().await;
                orders.lock().unwrap()[client].push(attempt);
                attempt
            }
        })
        .await
        .unwrap();
        assert!(observed.window_elapsed >= Duration::from_secs(1));
        assert_eq!(observed.clients.len(), CLIENTS);
        assert!(outside.lock().unwrap().iter().all(|order| order == &[0, 1]));
        for client in observed.clients {
            assert!(matches!(client[0].outcome, AttemptOutcome::Finished(0)));
            assert!(matches!(client[1].outcome, AttemptOutcome::Finished(1)));
        }
    }

    #[tokio::test]
    async fn workload_retains_unstarted_attempt_after_deadline() {
        let clients = (0..CLIENTS)
            .map(|client| {
                (0..2)
                    .map(|attempt| PlannedAttempt {
                        id: format!("client-{client}-attempt-{attempt}"),
                        scheduled_at: Duration::ZERO,
                        request: (),
                    })
                    .collect()
            })
            .collect();
        let observed = execute(clients, Duration::from_millis(40), |()| async {
            std::future::pending::<()>().await
        })
        .await
        .unwrap();
        for client in observed.clients {
            assert!(matches!(
                client[0].outcome,
                AttemptOutcome::TimedOut | AttemptOutcome::WindowClosed
            ));
            assert!(matches!(client[1].outcome, AttemptOutcome::WindowClosed));
            assert!(client[1].dispatched_at.is_none());
        }
    }
}
