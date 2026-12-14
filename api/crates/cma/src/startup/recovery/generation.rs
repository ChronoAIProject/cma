//! Build, activate and retire a single execution generation on the process listener.
use super::*;
mod quarantine;
use crate::{
    agent_manager::{AgentManager, DrainCause},
    image_manager_retirement,
};
use futures_util::future::BoxFuture;
use std::sync::Arc;

mod drain;
mod openapi;
use drain::{finish_drain, teardown};
use openapi::OpenApi;

const WORKER_POLL: Duration = Duration::from_millis(100);
const PREREQUISITE_LIMIT: Duration = Duration::from_secs(2);
const PREREQUISITE_TIMEOUT: &str =
    "Agent Manager readiness prerequisites expired before publication";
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
    let build: BoxFuture<'_, Result<StartupComposition, String>> =
        Box::pin(StartupComposition::build(
            config,
            #[cfg(feature = "qualification-hooks")]
            qualification.as_ref().map(|(_, registry)| registry.clone()),
        ));
    let composition = during_startup(Some(&dependency), observe("composition", build, |_| None));
    let composition = match finish_startup(gate, None, composition).await? {
        Ok(composition) => composition,
        Err(error) => return retry_if_temporary(Some(&dependency), gate, error),
    };
    let mut composition = match composition {
        StartupComposition::ReleaseQuarantined(router, outcomes) => {
            return quarantine::serve(config, gate, probe, &dependency, router, outcomes).await;
        }
        StartupComposition::Execution(composition) => *composition,
    };
    let schema_started = Clock::now();
    match tokio::select! {
        biased;
        () = gate.stopped() => return Ok(Outcome::Stopped),
        result = timeout(PREREQUISITE_LIMIT, during_startup(
            Some(&dependency),
            async {
                dependency::verify_lifecycle_schema(&probe.database).await?;
                crate::store::migrations::startup_schema::verify(
                    &probe.database,
                    config,
                    composition.runtime_pointer.is_some(),
                    // The cold pool retirement journal is retired with Warm Pool v2.
                    false,
                ).await.map_err(str::to_owned)
            },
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
        telemetry::http::ContextRuntimePolicy(config.runtime_policy()),
    ));
    let workers = composition.workers.clone();
    let mut openapi = OpenApi::default();
    let service = gate::Generation::new(
        openapi.protect(app),
        manager.clone(),
        composition.agent_relay.clone(),
        Some(dependency.clone()),
    )
    .with_execution((number, startup_started), composition.shard_router.clone());
    // Peers can route to the member as soon as registration commits, before
    // this process publishes its public router. Verify the transport first.
    let initialized = finish_startup(gate, Some(&admission), async {
        let remaining = tokio::select! {
            biased;
            () = gate.stopped() => return Ok(Duration::ZERO),
            () = dependency_failed(probe, &dependency) => return Err(
                "Agent Manager MongoDB topology or billing authority is incompatible".into()
            ),
            result = verify_provider(&dependency, composition.initialize_provider(&mut shutdown)) => {
                result.inspect_err(|_| gate.close_for(DrainCause::StartupStalled))?
            }
        };
        let activation_started = Clock::now();
        during_startup(Some(&dependency), activate(manager.as_ref())).await?;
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
        Ok(remaining)
    })
    .await
    .map_err(str::to_owned)
    .and_then(|result| result);
    let remaining = match initialized {
        Ok(remaining) => remaining,
        Err(error) => {
            if let Err(cleanup) = teardown(config, gate, service, manager.as_ref(), shutdown).await
            {
                return Err(format!("{error}. Generation drain failed: {cleanup}"));
            }
            return retry_if_temporary(Some(&dependency), gate, error);
        }
    };
    let mut admission_failed = None;
    let mut coverage_hold = None;
    let mut generation_deadline = None;
    if !gate.stopping() {
        tokio::select! {
            biased;
            () = gate.stopped() => (),
            () = dependency_failed(probe, &dependency) => (),
            () = manager_failed(manager.as_deref()) => (),
            result = wait_for_readiness(&service, &dependency, remaining) => {
                if let Err(error) = result {
                    gate.close_for(DrainCause::StartupStalled);
                    admission_failed = Some(error);
                } else if admission.open() && gate.publish(service.clone()) {
                    serving_entry(startup_started);
                    metrics::histogram!("cma_startup_ready_seconds", "outcome" => "published")
                        .record(startup_started.elapsed().as_secs_f64());
                    tracing::info!(generation = number, process_id = std::process::id(),
                        phase = "background_started", "Agent Manager starting supervised recovery");
                    coverage_hold = quarantine::coverage_hold(
                        &mut shutdown, &dependency, composition.creation_outcomes.clone(),
                    );
                    let pointer = composition.runtime_pointer.clone();
                    openapi.start(
                        dependency.clone(),
                        layer1_public::rest::openapi_cache::warm,
                    );
                    start_workers(composition, &mut shutdown);
                    crate::store::runtime_routing::MongoRuntimeRouting::start_reconciliation(config, &mut shutdown);
                    let failed = generation_failed(probe, &dependency, manager.as_deref(), &workers);
                    tokio::pin!(failed);
                    let result = {
                        // Keep the pool future off the startup polling stack.
                        let recover_pools =
                            Box::pin(start_pool_recovery(pointer, &admission, &mut shutdown));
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
            // A healthy store can outlive one member's heartbeat. The supervisor
            // join and majority expiry check below still fence its replacement.
            && manager.coordinator.membership_expired()
    });
    if let Some(manager) = recovering {
        manager.stop_admission();
        shutdown.signal();
        // A generation whose local work cannot be joined cannot be replaced.
        let join = async {
            service.join(deadline).await?;
            manager.join_recovering_supervisor(deadline).await?;
            let (workers, cache) = tokio::join!(
                shutdown.drain_contained_workers(deadline),
                openapi.join(deadline),
            );
            workers?;
            Ok(cache)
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
            manager.drain_after_membership_expiry(deadline),
        )
        .await?;
        joined?;
        quarantine::confirm_coverage_hold(coverage_hold).await?;
        if gate.stopping() {
            return Ok(Outcome::Stopped);
        }
        if dependency.has_failed() || probe.topology.has_failed() {
            return Err(
                "Agent Manager MongoDB topology or billing authority is incompatible".into(),
            );
        }
        return Ok(Outcome::Retry);
    }
    drain::teardown_with_openapi(
        config,
        gate,
        service,
        manager.as_ref(),
        shutdown,
        &mut openapi,
    )
    .await?;
    quarantine::confirm_coverage_hold(coverage_hold).await?;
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

async fn manager_failed(manager: Option<&AgentManager>) {
    if let Some(manager) = manager {
        manager.failed().await;
    } else {
        std::future::pending().await
    }
}

async fn verify_provider(
    dependency: &Dependency,
    verify_provider: impl Future<Output = Result<(), String>>,
) -> Result<Duration, String> {
    // Keep the original shared preflight budget. Registration has its own
    // deadline and must settle independently of these read-only checks.
    let started = Clock::now();
    timeout(PREREQUISITE_LIMIT, verify_provider)
        .await
        .map_err(|_| PREREQUISITE_TIMEOUT)?
        .inspect_err(|_| dependency.incompatible())?;
    Ok(PREREQUISITE_LIMIT.saturating_sub(started.elapsed()))
}

async fn wait_for_readiness(
    service: &gate::Generation,
    dependency: &Dependency,
    remaining: Duration,
) -> Result<(), String> {
    timeout(remaining, async {
        while !service.available() {
            dependency.refresh_ownership_gate();
            tokio::time::sleep(WORKER_POLL).await;
        }
        Ok(())
    })
    .await
    .map_err(|_| PREREQUISITE_TIMEOUT)?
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
