//! Build, activate and retire a single execution generation on the process listener.
use super::*;
use crate::{
    agent_manager::{AgentManager, DrainCause},
    image_manager_retirement,
};
use std::sync::{Arc, OnceLock};

const WORKER_POLL: Duration = Duration::from_millis(100);
const SCHEMA_DEADLINE: Duration = Duration::from_secs(2);
const NO_STARTUP_PROGRESS: Duration = Duration::from_secs(300);

pub(super) struct Attempt {
    pub check: crate::health::CompletedCheck,
    pub number: u64,
    pub started: Instant,
}
pub(super) enum Outcome {
    Stopped,
    Retry,
}

pub(super) async fn serve(
    config: &Config,
    gate: &Gate,
    task_cohorts: &telemetry::task_cohort::Cache,
    probe: &StartupProbe,
    attempt: Attempt,
    #[cfg(feature = "qualification-hooks")] qualification: Option<crate::qualification::Options>,
) -> Result<Outcome, String> {
    let Attempt {
        check,
        number,
        started: startup_started,
    } = attempt;
    let dependency = Dependency::with_database(probe.database.clone(), check);
    #[cfg(feature = "qualification-hooks")]
    let qualification =
        qualification.map(|options| (options, cma_qualification::Registry::default()));
    let composition = during_startup(
        Some(&dependency),
        observe(
            "composition",
            Box::pin(StartupComposition::build(
                config,
                #[cfg(feature = "qualification-hooks")]
                qualification.as_ref().map(|(_, registry)| registry.clone()),
            )),
            |_| None,
        ),
    );
    let composition = match finish_startup(gate, None, composition).await? {
        Ok(composition) => composition,
        Err(error) => return retry_if_temporary(Some(&dependency), gate, error),
    };
    let mut composition = match composition {
        StartupComposition::ReleaseQuarantined(router) => {
            let app = with_request_context(with_cors(router, config.cors_origins.clone()));
            let openapi = OpenApi::default();
            let service = gate::Generation::new(openapi.protect(app), None, None, None);
            let mut shutdown = ShutdownCoordinator::new();
            if gate.publish(service.clone()) {
                openapi.start(
                    &mut shutdown,
                    dependency.clone(),
                    layer1_public::rest::openapi_cache::warm,
                );
                tokio::select! {
                    biased;
                    () = gate.stopped() => (),
                    () = dependency.failed() => (),
                }
            }
            teardown(config, gate, service, None, shutdown).await?;
            openapi.result()?;
            return Ok(Outcome::Stopped);
        }
        StartupComposition::Execution(composition) => *composition,
    };
    let schema_started = Clock::now();
    match tokio::select! {
        biased;
        () = gate.stopped() => return Ok(Outcome::Stopped),
        result = timeout(SCHEMA_DEADLINE, during_startup(
            Some(&dependency),
            dependency::verify_lifecycle_schema(&probe.database),
        )) => result,
    } {
        Ok(Ok(())) => (),
        Ok(Err(error)) => return retry_if_temporary(Some(&dependency), gate, error),
        Err(_) if recovery_enabled(config) => return Ok(Outcome::Retry),
        Err(_) => return Err("Lifecycle schema verification exceeded its deadline".into()),
    }
    prerequisite(
        "migration_and_indexes",
        number,
        startup_started,
        schema_started,
    );
    let manager = composition.agent_manager.clone();
    if config.agent_manager_replicas.is_some() && manager.is_none() {
        return Err("Agent Manager membership is required for execution".into());
    }
    if let Some(manager) = &manager {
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
    let openapi = OpenApi::default();
    let service = gate::Generation::new(
        openapi.protect(app),
        manager.clone(),
        composition.agent_relay.clone(),
        Some(dependency.clone()),
    )
    .with_execution((number, startup_started), composition.shard_router.clone());
    let activation_started = Clock::now();
    let initialized = finish_startup(
        gate,
        Some(&admission),
        during_startup(Some(&dependency), activate(manager.as_ref())),
    )
    .await
    .map_err(str::to_owned)
    .and_then(|result| result);
    if let Err(error) = initialized {
        if let Err(cleanup) = teardown(config, gate, service, manager.as_ref(), shutdown).await {
            return Err(format!("{error}. Generation drain failed: {cleanup}"));
        }
        return retry_if_temporary(Some(&dependency), gate, error);
    }
    prerequisite(
        if manager.is_some() {
            "membership_activation"
        } else {
            "standalone_authority"
        },
        number,
        startup_started,
        activation_started,
    );
    let mut admission_failed = None;
    let mut generation_deadline = None;
    if !gate.stopping() {
        tokio::select! {
            biased;
            () = gate.stopped() => (),
            () = dependency_failed(probe, &dependency) => (),
            () = manager_failed(manager.as_deref()) => (),
            result = wait_for_dependency(&service, &dependency) => {
                if let Err(error) = result {
                    gate.close_for(DrainCause::StartupStalled);
                    admission_failed = Some(error);
                } else if admission.open() && gate.publish(service.clone()) {
                    'published: {
                        serving_entry(startup_started);
                        metrics::histogram!("cma_startup_ready_seconds", "outcome" => "published")
                            .record(startup_started.elapsed().as_secs_f64());
                        tracing::info!(generation = number, process_id = std::process::id(),
                            phase = "background_started", "Agent Manager starting supervised recovery");
                        let pointer = composition.runtime_pointer.clone();
                        let pools = config.runtime.agent_sandbox_home_policy.as_ref()
                            .map(|_| composition.native_warm_pools.clone());
                        openapi.start(
                            &mut shutdown,
                            dependency.clone(),
                            layer1_public::rest::openapi_cache::warm,
                        );
                        let verified = tokio::select! {
                            biased;
                            () = gate.stopped() => break 'published,
                            () = dependency_failed(probe, &dependency) => break 'published,
                            () = manager_failed(manager.as_deref()) => break 'published,
                            result = composition.verify_provider() => result,
                        };
                        if let Err(error) = verified {
                            dependency.incompatible();
                            admission_failed = Some(error);
                            break 'published;
                        }
                        start_workers(composition, &mut shutdown);
                        crate::store::runtime_routing::MongoRuntimeRouting::start_reconciliation(config, &mut shutdown);
                        let failed = generation_failed(probe, &dependency, manager.as_deref(), &workers);
                        tokio::pin!(failed);
                        let result = {
                            // Keep the pool future off the startup polling stack.
                            let recover_pools =
                                Box::pin(start_pool_recovery(pointer, pools, &admission, &mut shutdown));
                            let pools_ready = finish_startup(gate, Some(&admission), recover_pools);
                            tokio::pin!(pools_ready);
                            tokio::select! {
                                biased;
                                () = &mut failed => {
                                    admission.close();
                                    gate.withdraw();
                                    if let Some(manager) = &manager {
                                        manager.stop_admission();
                                    }
                                    let deadline = Clock::now() + shutdown::CONTAINED_PROCESS_LIMIT;
                                    generation_deadline = Some(deadline);
                                    finish_drain(gate, deadline, async {
                                        if pools_ready.await.map_err(str::to_owned)?.is_err() {
                                            tracing::warn!("Pool recovery ended with an error during generation withdrawal");
                                        }
                                        Ok(false)
                                    }).await
                                }
                                result = &mut pools_ready => result
                                    .map_err(str::to_owned).and_then(|result| result).map(|()| true),
                            }
                        };
                        match result {
                            Ok(false) => (),
                            Ok(true) => {
                                tracing::info!(generation = number, process_id = std::process::id(),
                                    phase = "pool_recovery_completed", "Agent Manager background progress");
                                tokio::select! {
                                    biased;
                                    () = gate.stopped() => (),
                                    () = failed => (),
                                }
                            }
                            Err(error) => admission_failed = Some(error),
                        }
                    }
                }
            }
        }
    }
    admission.close();
    gate.withdraw();
    tracing::info!(
        generation = number,
        process_id = std::process::id(),
        phase = "withdrawn",
        elapsed_ms = startup_started.elapsed().as_millis(),
        "Agent Manager withdrew execution admission"
    );
    let deadline =
        generation_deadline.unwrap_or_else(|| Clock::now() + shutdown::CONTAINED_PROCESS_LIMIT);
    let recovering = manager.as_ref().filter(|manager| {
        admission_failed.is_none()
            && recovery_enabled(config)
            && !gate.stopping()
            && !dependency.has_failed()
            && !probe.topology.has_failed()
            && manager.coordinator.membership_expired()
            && dependency.lost_since().is_some()
    });
    if let Some(manager) = recovering {
        manager.stop_admission();
        shutdown.signal();
        // A generation whose local work cannot be joined cannot be replaced.
        let join = async {
            service.join(deadline).await?;
            manager.join_recovering_supervisor(deadline).await?;
            openapi.join_workers(shutdown, deadline).await
        };
        let joined = finish_drain(gate, deadline, join).await?;
        drop(service);
        if await_mongo(probe, gate, number).await?.is_none() {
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
        joined?;
        return Ok(Outcome::Retry);
    }
    teardown(config, gate, service, manager.as_ref(), shutdown).await?;
    openapi.result()?;
    if let Some(error) = admission_failed {
        Err(error)
    } else if gate.stopping() {
        Ok(Outcome::Stopped)
    } else if dependency.has_failed() || probe.topology.has_failed() {
        Err("Agent Manager MongoDB topology or billing authority is incompatible".into())
    } else if !config.features.am_startup_health_serving
        && !config.features.am_failure_containment_enabled
    {
        Ok(Outcome::Stopped)
    } else {
        Err("Agent Manager generation failed without recoverable membership expiry".into())
    }
}

#[derive(Clone, Default)]
struct OpenApi(Arc<OnceLock<Result<(), String>>>);

impl OpenApi {
    fn protect(&self, app: Router) -> Router {
        app.layer(axum::middleware::from_fn_with_state(
            self.clone(),
            |axum::extract::State(openapi): axum::extract::State<Self>,
             request: axum::extract::Request,
             next: axum::middleware::Next| async move {
                use axum::response::IntoResponse as _;
                if matches!(
                    request.uri().path(),
                    "/openapi.json" | "/agent-manager/openapi.json"
                ) && !matches!(openapi.0.get(), Some(Ok(())))
                {
                    return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response();
                }
                next.run(request).await
            },
        ))
    }

    fn start(
        &self,
        shutdown: &mut ShutdownCoordinator,
        dependency: Dependency,
        warm: impl FnOnce() + Send + 'static,
    ) {
        let outcome = self.0.clone();
        shutdown.push(
            "openapi_warmup",
            tokio::task::spawn_blocking(move || {
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(warm)).map_err(|panic| {
                        let reason = panic
                            .downcast_ref::<String>()
                            .map(String::as_str)
                            .or_else(|| panic.downcast_ref::<&str>().copied())
                            .unwrap_or("initializer panicked");
                        format!("OpenAPI cache initialization failed: {reason}")
                    });
                let failed = result.is_err();
                let _ = outcome.set(result);
                if failed {
                    dependency.incompatible();
                }
            }),
        );
    }

    fn result(&self) -> Result<(), String> {
        self.0.get().cloned().unwrap_or(Ok(()))
    }

    async fn join_workers(
        &self,
        shutdown: ShutdownCoordinator,
        deadline: Clock,
    ) -> Result<Result<(), String>, String> {
        shutdown.drain_contained_workers(deadline).await?;
        Ok(self.result())
    }
}

async fn during_startup<T>(dependency: Option<&Dependency>, work: impl Future<Output = T>) -> T {
    match dependency {
        Some(dependency) => dependency::OBSERVE.scope(dependency.clone(), work).await,
        None => work.await,
    }
}

async fn dependency_failed(probe: &StartupProbe, dependency: &Dependency) {
    tokio::select! {
        () = probe.topology.failed() => (),
        () = dependency.failed() => (),
    }
}

async fn generation_failed(
    probe: &StartupProbe,
    dependency: &Dependency,
    manager: Option<&AgentManager>,
    workers: &crate::worker_supervision::Workers,
) {
    tokio::select! {
        () = dependency_failed(probe, dependency) => (),
        () = manager_failed(manager) => (),
        () = wait_for_worker_failure(workers) => (),
    }
}

async fn wait_for_worker_failure(workers: &crate::worker_supervision::Workers) {
    loop {
        if let Some(failed) = workers
            .snapshot()
            .into_iter()
            .find(|worker| worker.required && matches!(worker.state, "restart_limited" | "stopped"))
        {
            tracing::error!(
                worker = failed.worker,
                state = failed.state,
                "required worker lost execution capacity"
            );
            return;
        }
        tokio::time::sleep(WORKER_POLL).await;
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

async fn activate(manager: Option<&Arc<AgentManager>>) -> Result<(), String> {
    if let Some(manager) = manager {
        manager.activate().await?;
        if !manager.is_ready() {
            return Err("Agent Manager membership activation is unconfirmed".into());
        }
    }
    Ok(())
}

async fn teardown(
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

async fn finish_drain<T>(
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

async fn manager_failed(manager: Option<&AgentManager>) {
    if let Some(manager) = manager {
        manager.failed().await;
    } else {
        std::future::pending().await
    }
}

async fn wait_for_dependency(
    service: &gate::Generation,
    dependency: &Dependency,
) -> Result<(), String> {
    let deadline = Clock::now() + SCHEMA_DEADLINE;
    loop {
        if service.available() {
            return Ok(());
        }
        if Clock::now() >= deadline {
            return Err("Agent Manager readiness prerequisites expired before publication".into());
        }
        dependency.refresh_ownership_gate();
        tokio::time::sleep(WORKER_POLL).await;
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
pub(super) mod tests;
