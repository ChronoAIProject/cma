//! Build, activate and retire a single execution generation on the process listener.
use super::*;
use crate::{
    agent_manager::{AgentManager, DrainCause},
    image_manager_retirement,
};
use std::sync::Arc;

const READY_POLL: Duration = Duration::from_millis(100);
const NO_STARTUP_PROGRESS: Duration = Duration::from_secs(300);

pub(super) enum Outcome {
    Stopped,
    Retry,
}

pub(super) async fn serve(
    config: &Config,
    gate: &Gate,
    task_cohorts: &telemetry::task_cohort::Cache,
    probe: Option<&StartupProbe>,
    startup_started: Instant,
    #[cfg(feature = "qualification-hooks")] qualification: Option<crate::qualification::Options>,
) -> Result<Outcome, String> {
    let dependency = probe.map(|probe| Dependency::with_database(probe.database.clone()));
    #[cfg(feature = "qualification-hooks")]
    let qualification =
        qualification.map(|options| (options, cma_qualification::Registry::default()));
    let composition = during_startup(
        dependency.as_ref(),
        observe(
            "composition",
            StartupComposition::build(
                config,
                #[cfg(feature = "qualification-hooks")]
                qualification.as_ref().map(|(_, registry)| registry.clone()),
            ),
            |_| None,
        ),
    );
    let composition = match finish_startup(gate, None, composition).await? {
        Ok(composition) => composition,
        Err(error) => return retry_if_temporary(dependency.as_ref(), gate, error),
    };
    let mut composition = match composition {
        StartupComposition::ReleaseQuarantined(router) => {
            let app = with_request_context(with_cors(router, config.cors_origins.clone()));
            let service = gate::Generation::new(app, None, None, None);
            if gate.publish(service.clone()) {
                gate.stopped().await;
            }
            let deadline = gate
                .stop_deadline()
                .unwrap_or_else(|| Clock::now() + PRESTOP_LIMIT);
            return service.join(deadline).await.map(|()| Outcome::Stopped);
        }
        StartupComposition::Execution(composition) => *composition,
    };
    let manager = composition.agent_manager.clone();
    if let (Some(dependency), Some(manager)) = (&dependency, &manager) {
        dependency.track(manager);
    }
    let mut shutdown = ShutdownCoordinator::new();
    let admission = Admission::new();
    #[cfg(feature = "qualification-hooks")]
    if let Some((options, registry)) = qualification.filter(|_| !gate.stopping()) {
        let server = finish_startup(
            gate,
            None,
            options.bind(
                registry,
                manager.as_ref().map(|manager| manager.coordinator.clone()),
                config,
            ),
        )
        .await??;
        let stop = shutdown.subscribe();
        shutdown.push(tokio::spawn(async move {
            signalled(stop).await;
            server
                .stop()
                .await
                .expect("qualification server terminated cleanly");
        }));
    }
    composition.worker_observations = composition
        .worker_observations
        .with_task_audit(task_cohorts.clone(), config.task_audit.clone());
    let router = with_cors(
        std::mem::take(&mut composition.router),
        config.cors_origins.clone(),
    );
    let app = with_request_context(image_manager_retirement::mount(router)).layer(axum::Extension(
        telemetry::http::ContextDiagnosticsEnabled(config.features.context_diagnostics),
    ));
    let workers = composition.workers.clone();
    let service = gate::Generation::new(
        app,
        manager.clone(),
        composition.agent_relay.clone(),
        dependency.clone(),
    );
    let init = during_startup(
        dependency.as_ref(),
        initialize(composition, &admission, &mut shutdown, gate),
    );
    let initialized = finish_startup(gate, Some(&admission), init).await?;
    if let Err(error) = initialized {
        teardown(config, gate, service, manager.as_ref(), shutdown).await?;
        return retry_if_temporary(dependency.as_ref(), gate, error);
    }
    if !gate.stopping() {
        tokio::select! {
            biased;
            () = gate.stopped() => (),
            () = dependency_failed(probe, dependency.as_ref()) => (),
            () = manager_failed(manager.as_deref()) => (),
            () = wait_ready(&service, &workers, probe.is_some()) => {
                if admission.open() && gate.publish(service.clone()) {
                    serving_entry(startup_started);
                    tokio::select! {
                        biased;
                        () = gate.stopped() => (),
                        () = dependency_failed(probe, dependency.as_ref()) => (),
                        () = manager_failed(manager.as_deref()) => (),
                    }
                }
            }
        }
    }
    admission.close();
    gate.withdraw();
    let deadline = Clock::now() + shutdown::CONTAINED_PROCESS_LIMIT;
    let recovering = probe.zip(dependency.as_ref()).zip(manager.as_ref()).filter(
        |((probe, dependency), manager)| {
            !gate.stopping()
                && !dependency.has_failed()
                && !probe.topology.has_failed()
                && manager.coordinator.membership_expired()
                && dependency.lost_since().is_some()
        },
    );
    if let Some(((probe, _), manager)) = recovering {
        manager.stop_admission();
        shutdown.signal();
        // A generation whose local work cannot be joined cannot be replaced.
        let join = async {
            service.join(deadline).await?;
            manager.join_recovering_supervisor(deadline).await?;
            shutdown.drain_contained_workers(deadline).await
        };
        finish_drain(gate, deadline, join).await?;
        drop(service);
        if !await_mongo(probe, gate, 0).await? {
            return Err(
                "Agent Manager durable drain could not be confirmed while MongoDB was unavailable"
                    .into(),
            );
        }
        let deadline = Clock::now() + PRESTOP_LIMIT;
        finish_drain(
            gate,
            deadline,
            manager.drain_contained(DrainCause::OwnershipFailure, deadline),
        )
        .await?;
        return Ok(Outcome::Retry);
    }
    teardown(config, gate, service, manager.as_ref(), shutdown).await?;
    if gate.stopping() {
        Ok(Outcome::Stopped)
    } else if dependency.as_ref().is_some_and(Dependency::has_failed)
        || probe.is_some_and(|probe| probe.topology.has_failed())
    {
        Err("Agent Manager MongoDB topology or billing authority is incompatible".into())
    } else if !config.features.am_startup_health_serving
        && !config.features.am_failure_containment_enabled
    {
        Ok(Outcome::Stopped)
    } else {
        Err("Agent Manager generation failed without recoverable membership expiry".into())
    }
}

async fn during_startup<T>(dependency: Option<&Dependency>, work: impl Future<Output = T>) -> T {
    match dependency {
        Some(dependency) => dependency::OBSERVE.scope(dependency.clone(), work).await,
        None => work.await,
    }
}

async fn dependency_failed(probe: Option<&StartupProbe>, dependency: Option<&Dependency>) {
    if let (Some(probe), Some(dependency)) = (probe, dependency) {
        tokio::select! {
            () = probe.topology.failed() => (),
            () = dependency.failed() => (),
        }
    } else {
        std::future::pending().await
    }
}

async fn finish_startup<T>(
    gate: &Gate,
    admission: Option<&Admission>,
    work: impl Future<Output = Result<T, String>>,
) -> Result<Result<T, String>, &'static str> {
    let progress = crate::startup_timing::Progress::new();
    let work = progress.scope(work);
    tokio::pin!(work);
    let stalled = tokio::select! {
        biased;
        () = gate.stopped() => false,
        result = &mut work => return Ok(result),
        () = progress.stalled(NO_STARTUP_PROGRESS) => true,
    };
    if stalled {
        gate.close();
    }
    if let Some(admission) = admission {
        admission.close();
    }
    // Startup may already have issued writes. Join them by the first process
    // deadline and preserve an unsuccessful outcome if cleanup is unconfirmed.
    let deadline = gate.stop_deadline().expect("process drain is latched");
    let outcome = timeout_at(deadline, &mut work)
        .await
        .map_err(|_| "Agent Manager startup did not quiesce")?;
    if stalled {
        return Ok(Err(
            "Agent Manager startup exceeded its progress deadline".into()
        ));
    }
    Ok(outcome)
}

async fn initialize(
    composition: ControlPlaneComposition,
    admission: &Admission,
    shutdown: &mut ShutdownCoordinator,
    gate: &Gate,
) -> Result<(), String> {
    if gate.stopping() {
        return Ok(());
    }
    let (writer_ready, outcome) = warm_pools(&composition, Some(admission), shutdown).await?;
    if matches!(outcome, WarmPoolStartup::Stopping) || gate.stopping() {
        return Ok(());
    }
    initialize_sandboxes(&composition, Some(admission)).await?;
    if gate.stopping() {
        return Ok(());
    }
    activate_and_start_workers(composition, shutdown, Some(admission), writer_ready).await
}

async fn teardown(
    config: &Config,
    gate: &Gate,
    service: Arc<gate::Generation>,
    manager: Option<&Arc<AgentManager>>,
    shutdown: ShutdownCoordinator,
) -> Result<(), String> {
    gate.withdraw();
    if !config.features.am_failure_containment_enabled {
        let deadline = Clock::now() + HTTP_DRAIN_TIMEOUT;
        return finish_drain(gate, deadline, async {
            let drained = shutdown.drain_agent_manager(manager.map(Arc::as_ref)).await;
            let requests = service.join(deadline).await;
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
        let (requests, drained) = tokio::join!(service.join(deadline), ownership);
        drop(service);
        let workers = shutdown.drain_contained_workers(deadline).await;
        drained.and(requests).and(workers)
    })
    .await
}

async fn finish_drain(
    gate: &Gate,
    deadline: Clock,
    work: impl Future<Output = Result<(), String>>,
) -> Result<(), String> {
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

async fn manager_failed(manager: Option<&AgentManager>) {
    if let Some(manager) = manager {
        manager.failed().await;
    } else {
        std::future::pending().await
    }
}

async fn wait_ready(
    service: &gate::Generation,
    workers: &crate::worker_supervision::Workers,
    recovering: bool,
) {
    if !recovering {
        return;
    }
    loop {
        if service.available() && workers.snapshot().iter().all(|worker| worker.available()) {
            return;
        }
        tokio::time::sleep(READY_POLL).await;
    }
}

fn retry_if_temporary(
    dependency: Option<&Dependency>,
    gate: &Gate,
    error: String,
) -> Result<Outcome, String> {
    if !gate.stopping() && dependency.is_some_and(Dependency::startup_failed_temporarily) {
        Ok(Outcome::Retry)
    } else {
        Err(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn drain_latched_during_expiry_teardown_shortens_its_deadline() {
        let gate = Gate::new();
        let starting = Clock::now();
        let request = async {
            tokio::time::sleep(Duration::from_secs(4)).await;
            gate.close();
        };
        let teardown = finish_drain(
            &gate,
            starting + shutdown::CONTAINED_PROCESS_LIMIT,
            std::future::pending(),
        );
        let ((), result) = tokio::join!(request, teardown);
        assert!(result.is_err());
        assert_eq!(starting.elapsed(), Duration::from_secs(4) + PRESTOP_LIMIT);
    }

    #[tokio::test(start_paused = true)]
    async fn slow_startup_can_complete_after_a_new_progress_checkpoint() {
        let gate = Gate::new();
        let checkpoint_interval = Duration::from_secs(225);
        let result = finish_startup(&gate, None, async {
            tokio::time::sleep(checkpoint_interval).await;
            crate::startup_timing::record_progress();
            tokio::time::sleep(checkpoint_interval).await;
            Ok("composed")
        })
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result, "composed");
        assert!(!gate.stopping());
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_startup_closes_admission_and_bounds_the_join() {
        let gate = Gate::new();
        let admission = Admission::new();
        let started = Clock::now();
        let result = finish_startup::<()>(&gate, Some(&admission), std::future::pending()).await;
        assert_eq!(result.unwrap_err(), "Agent Manager startup did not quiesce");
        assert_eq!(started.elapsed(), NO_STARTUP_PROGRESS + PRESTOP_LIMIT);
        assert!(gate.stopping());
        assert!(admission.is_draining());
    }

    #[tokio::test(start_paused = true)]
    async fn signed_drain_reports_success_only_after_legacy_workers_join() {
        assert_legacy_ack(Some(Duration::from_secs(3))).await;
        assert_legacy_ack(None).await;
    }

    async fn assert_legacy_ack(worker_delay: Option<Duration>) {
        let gate = Gate::new();
        let config = crate::config::test_fixture::configured(&[]).unwrap();
        let service = gate::Generation::new(Router::new(), None, None, None);
        let mut shutdown = ShutdownCoordinator::new();
        let stop = shutdown.subscribe();
        let mut worker = tokio::spawn(async move {
            signalled(stop).await;
            match worker_delay {
                Some(delay) => tokio::time::sleep(delay).await,
                None => std::future::pending().await,
            }
        });
        let handle = worker.abort_handle();
        shutdown.push(tokio::spawn(async move {
            let _ = (&mut worker).await;
        }));
        let owner = async {
            gate.stopped().await;
            let result = teardown(&config, &gate, service, None, shutdown).await;
            gate.drained(&result);
        };
        let starting = Clock::now();
        let ((), result) = tokio::join!(owner, gate.drain());
        handle.abort();
        assert_eq!(result.is_ok(), worker_delay.is_some());
        assert_eq!(starting.elapsed(), worker_delay.unwrap_or(PRESTOP_LIMIT));
    }
}
