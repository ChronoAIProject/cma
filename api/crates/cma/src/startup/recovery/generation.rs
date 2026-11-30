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
    settings: &effective_config::Publication,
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
                settings.reader(),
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
            settings.publish();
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
        shutdown.push(
            "qualification",
            tokio::spawn(async move {
                signalled(stop).await;
                server
                    .stop()
                    .await
                    .expect("qualification server terminated cleanly");
            }),
        );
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
    let mut admission_failed = None;
    if !gate.stopping() {
        tokio::select! {
            biased;
            () = gate.stopped() => (),
            () = dependency_failed(probe, dependency.as_ref()) => (),
            () = manager_failed(manager.as_deref()) => (),
            result = wait_ready(dependency.as_ref(), || {
                service.available() && workers.snapshot().iter().all(|worker| worker.available())
            }) => {
                if let Err(error) = result {
                    gate.close_for(DrainCause::StartupStalled);
                    admission_failed = Some(error);
                } else if admission.open() && publish(gate, service.clone(), settings) {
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
    if let Some(error) = admission_failed {
        Err(error.into())
    } else if gate.stopping() {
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
        gate.close_for(DrainCause::StartupStalled);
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
        return finish_legacy_drain(gate, async {
            let drained = shutdown.drain_agent_manager(manager.map(Arc::as_ref)).await;
            let requests = service.join(Clock::now() + HTTP_DRAIN_TIMEOUT).await;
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
    dependency: Option<&Dependency>,
    ready: impl Fn() -> bool,
) -> Result<(), &'static str> {
    let Some(dependency) = dependency else {
        return Ok(());
    };
    let mut deadline = Clock::now() + NO_STARTUP_PROGRESS;
    loop {
        if ready() {
            return Ok(());
        }
        if dependency.waiting_for_connectivity() {
            deadline = Clock::now() + NO_STARTUP_PROGRESS;
        } else if Clock::now() >= deadline {
            return Err("Agent Manager startup readiness exceeded its progress deadline");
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
mod tests;

fn publish(
    gate: &Gate,
    service: Arc<gate::Generation>,
    settings: &effective_config::Publication,
) -> bool {
    settings.publish();
    gate.publish(service)
}
