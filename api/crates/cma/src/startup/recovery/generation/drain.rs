//! Withdraw and join an execution generation.
use super::*;

pub(super) async fn teardown_with_openapi(
    config: &Config,
    gate: &Gate,
    service: Arc<gate::Generation>,
    manager: Option<&Arc<AgentManager>>,
    shutdown: ShutdownCoordinator,
    openapi: &mut OpenApi,
) -> Result<(), String> {
    let deadline = gate
        .stop_deadline()
        .unwrap_or_else(|| Clock::now() + PRESTOP_LIMIT);
    let (drained, cache) = tokio::join!(
        teardown(config, gate, service, manager, shutdown),
        openapi.join(deadline),
    );
    drained.and(cache)
}

pub(super) async fn teardown(
    config: &Config,
    gate: &Gate,
    service: Arc<gate::Generation>,
    manager: Option<&Arc<AgentManager>>,
    shutdown: ShutdownCoordinator,
) -> Result<(), String> {
    gate.withdraw();
    service.drain_placement();
    if !config.features.am_failure_containment_enabled {
        return finish_legacy_drain(gate, async {
            let (drained, requests) = tokio::join!(
                shutdown.drain_agent_manager(manager.map(Arc::as_ref)),
                service.join(Clock::now() + HTTP_DRAIN_TIMEOUT),
            );
            drop(service);
            finish(shutdown, drained.and(requests)).await
        })
        .await;
    }
    let deadline = gate
        .stop_deadline()
        .unwrap_or_else(|| Clock::now() + PRESTOP_LIMIT);
    let cause = gate.stop_cause().unwrap_or(DrainCause::OwnershipFailure);
    if let Some(manager) = manager {
        manager.stop_admission();
    }
    finish_drain(gate, deadline, async {
        let ownership = async {
            match manager {
                Some(manager) => manager.drain_contained(cause, deadline).await,
                None => Ok(()),
            }
        };
        let request_deadline = deadline.min(Clock::now() + Duration::from_secs(8));
        let (requests, drained) = tokio::join!(service.join(request_deadline), ownership);
        drop(service);
        let workers = shutdown.drain_contained_workers(deadline).await;
        drained.and(requests).and(workers)
    })
    .await
}

async fn finish_legacy_drain(
    gate: &Gate,
    work: impl Future<Output = Result<(), String>>,
) -> Result<(), String> {
    tokio::pin!(work);
    tokio::select! {
        biased;
        () = gate.stopped() => {
            if gate.stop_cause() == Some(DrainCause::Shutdown) {
                work.await
            } else {
                timeout_at(gate.stop_deadline().expect("process drain is latched"), &mut work)
                    .await
                    .map_err(|_| "Agent Manager generation teardown exceeded its deadline")?
            }
        }
        result = &mut work => result,
    }
}

pub(super) async fn finish_drain<T>(
    gate: &Gate,
    deadline: Clock,
    work: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    tokio::pin!(work);
    let outcome = tokio::select! {
        biased;
        () = gate.stopped() => {
            let stop = gate.stop_deadline().expect("process drain is latched");
            timeout_at(deadline.min(stop), &mut work).await
        }
        result = timeout_at(deadline, &mut work) => result,
    };
    outcome.map_err(|_| "Agent Manager generation teardown exceeded its deadline")?
}
