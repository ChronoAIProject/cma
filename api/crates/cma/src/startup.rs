//! Initialize execution authority and manage the API listener.
mod admission;
#[cfg(test)]
mod early;
mod recovery;
pub(crate) use admission::Admission;
pub(crate) use recovery::{observe_mongo_request_error, observe_mongo_startup_error, Dependency};
use std::{
    future::{Future, IntoFuture},
    net::SocketAddr,
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::Router;
use tokio::{net::TcpListener, sync::watch};

use crate::{
    agent_manager,
    composition::{self, ControlPlaneComposition, StartupComposition},
    config::{Config, StartupConfig},
    read_telemetry,
    shutdown::{self, signalled, ShutdownCoordinator},
    startup_timing::{observe, observe_managed_machine_scope, Phase},
    telemetry,
    warm_pools::{startup::WarmPoolStartup, NativeWarmPools},
    with_cors, with_request_context,
};

// Match the Gateway's longest accepted connection before draining workers.
const HTTP_DRAIN_TIMEOUT: Duration = Duration::from_secs(660);

pub(crate) async fn serve() -> Result<(), String> {
    serve_inner(
        #[cfg(feature = "qualification-hooks")]
        None,
    )
    .await
}

#[cfg(feature = "qualification-hooks")]
pub(crate) async fn serve_qualified(options: crate::qualification::Options) -> Result<(), String> {
    serve_inner(Some(options)).await
}

async fn serve_inner(
    #[cfg(feature = "qualification-hooks")] qualification: Option<crate::qualification::Options>,
) -> Result<(), String> {
    let startup_started = Instant::now();
    let config = StartupConfig::from_env()
        .map_err(|error| format!("configuration is not usable: {error}"))?;
    let config = match config {
        StartupConfig::Execution(config) => *config,
        StartupConfig::BackendFree(config) => {
            #[cfg(feature = "qualification-hooks")]
            if qualification.is_some() {
                return Err("qualification requires an execution daemon".into());
            }
            return composition::backend_free::serve(*config).await;
        }
    };
    if std::env::args().nth(1).as_deref() == Some("--agent-manager-drain") {
        return agent_manager::relay::prestop(&config).await;
    }
    if config.terminal_observation {
        layer3_adapter::terminal_observation::enable(
            option_env!("CHRONO_BUILD_SHA").unwrap_or("development"),
        );
    }
    observe_managed_machine_scope(
        config.features.managed_machine_updates,
        config.features.runtime_image_origin_enabled,
    );
    let recorder = telemetry::install()?;
    let started_at = telemetry::timestamp() - startup_started.elapsed().as_secs_f64();
    metrics::gauge!("cma_startup_process_timestamp_seconds").set(started_at);
    tracing::info!(
        process_id = std::process::id(),
        started_at,
        "Agent Manager startup entered"
    );
    let task_cohorts = telemetry::task_cohort::Cache::default();
    let _metrics_server =
        telemetry::server::Server::start(config.metrics_bind, recorder, task_cohorts.clone())
            .await?;
    recovery::serve(
        config,
        task_cohorts,
        startup_started,
        #[cfg(feature = "qualification-hooks")]
        qualification,
    )
    .await
}

async fn start_pool_recovery(
    pointer: Option<Arc<crate::runtime_pointer::RuntimePointerController>>,
    pools: Option<Arc<NativeWarmPools>>,
    admission: &Admission,
    shutdown: &mut ShutdownCoordinator,
) -> Result<(), String> {
    #[cfg(test)]
    hold_pool_recovery_for_test().await?;
    if admission.is_draining() {
        return Ok(());
    }
    if let Some(controller) = pointer {
        let (writer_ready, booting) = watch::channel(false);
        controller.register_boot().await?;
        shutdown.push(
            "runtime_pointer_heartbeat",
            controller.spawn_heartbeat(booting, shutdown.subscribe()),
        );
        if admission.is_draining() {
            return Ok(());
        }
        if !controller.following_configured() {
            controller
                .set_following(false)
                .await
                .map_err(|error| error.to_string())?;
        }
        let outcome = pointer_pool_startup(&controller, Some(admission)).await?;
        if !matches!(outcome, WarmPoolStartup::Stopping) && !admission.is_draining() {
            writer_ready.send_replace(true);
            shutdown.push(
                "runtime_pointer_reconciliation",
                controller.spawn(shutdown.subscribe()),
            );
        }
    } else if let Some(pools) = pools {
        fixed_pool_startup(&pools, Some(admission)).await?;
    }
    Ok(())
}

pub(crate) async fn pointer_pool_startup(
    controller: &crate::runtime_pointer::RuntimePointerController,
    admission: Option<&Admission>,
) -> Result<WarmPoolStartup, String> {
    observe(
        "default_warm_pool_configuration",
        controller.bootstrap(),
        |_| None,
    )
    .await?;
    observe_pool_readiness(controller.await_active_ready(admission)).await
}

pub(crate) async fn fixed_pool_startup(
    pools: &NativeWarmPools,
    admission: Option<&Admission>,
) -> Result<WarmPoolStartup, String> {
    let held = observe(
        "default_warm_pool_configuration",
        pools.ensure_fixed_defaults(),
        |_| None,
    )
    .await
    .map_err(|error| format!("native warm pool default is not usable: {error:?}"))?;
    observe_pool_readiness(async {
        if admission.is_some_and(Admission::is_draining) {
            return Ok(WarmPoolStartup::Stopping);
        }
        if pools.default_held(false) {
            return Ok(WarmPoolStartup::ConfigurationDrift);
        }
        let readiness = pools
            .await_fixed_default_ready(admission)
            .await
            .map_err(|error| format!("native warm pool startup readiness failed: {error:?}"))?;
        // Capacity deferral carries proof needed by the caller. A held machine
        // lane has already reported its drift during default configuration.
        if held
            && matches!(
                readiness,
                WarmPoolStartup::Ready | WarmPoolStartup::ZeroTarget
            )
        {
            return Ok(WarmPoolStartup::ConfigurationDrift);
        }
        Ok(readiness)
    })
    .await
}

async fn observe_pool_readiness(
    readiness: impl Future<Output = Result<WarmPoolStartup, String>>,
) -> Result<WarmPoolStartup, String> {
    let phase = Phase::new("default_warm_pool_readiness");
    let result = readiness.await;
    let (outcome, desired) = match &result {
        Ok(WarmPoolStartup::Ready) => ("ok", None),
        Ok(WarmPoolStartup::ZeroTarget) => ("zero_target", None),
        Ok(WarmPoolStartup::ConfigurationDrift) => ("configuration_drift", None),
        Ok(WarmPoolStartup::CapacityDeferred(proof)) => {
            ("capacity_deferred", Some(proof.desired() as usize))
        }
        Ok(WarmPoolStartup::Stopping) => ("stopped", None),
        Err(_) => ("error", None),
    };
    crate::warm_pools::telemetry::startup(outcome);
    phase.finish(outcome, desired);
    result
}

async fn bind(address: SocketAddr) -> Result<TcpListener, String> {
    observe("socket_bind", TcpListener::bind(address), |_| Some(1))
        .await
        .map_err(|error| format!("cannot bind {address}: {error}"))
}

fn listening(config: &Config) {
    tracing::info!(
        target: "cma",
        bind = %config.bind,
        public_url = %config.public_url,
        auth_mode = config.auth_mode_name(),
        "CMA listening"
    );
}

fn serving_entry(startup_started: Instant) {
    // Entry into HTTP execution serving is separate from an observed Ready response.
    tracing::info!(target: "cma_startup", parent: None,
        phase = "serving_entry", elapsed_ms = startup_started.elapsed().as_millis(),
        timing_basis = "serve_entry", outcome = "ok", "API startup serving entry");
}

fn start_workers(mut composition: ControlPlaneComposition, shutdown: &mut ShutdownCoordinator) {
    composition.start_lifecycle_generation(shutdown);
    composition::activity::spawn(composition.activity_worker, shutdown);
    shutdown.push(
        "read_telemetry",
        read_telemetry::spawn(shutdown.subscribe()),
    );
    shutdown.push(
        "actor_link_renewal",
        composition
            .auth
            .spawn_actor_link_renewal(shutdown.subscribe()),
    );
    shutdown.push("bindings", composition.bindings.spawn(shutdown.subscribe()));
    if let Some(bots) = composition.bots {
        shutdown.push("bots", bots.spawn(shutdown.subscribe()));
    }
    if let Some(continuations) = composition.actor_continuations {
        shutdown.push(
            "actor_continuations",
            continuations.spawn(shutdown.subscribe()),
        );
    }
    let worker_signal = shutdown.subscribe();
    shutdown.push(
        "launches",
        composition
            .launch_scheduler
            .spawn_supervised(worker_signal, composition.workers.get("launches")),
    );
    shutdown.push(
        "agent_commands",
        composition.command_scheduler.spawn_supervised(
            shutdown.subscribe(),
            composition.workers.get("agent_commands"),
        ),
    );
    shutdown.push(
        "sandbox_commands",
        composition.sandbox_control_scheduler.spawn_supervised(
            shutdown.subscribe(),
            composition.workers.get("sandbox_commands"),
        ),
    );
    shutdown.push(
        "worker_observations",
        composition.worker_observations.spawn(shutdown.subscribe()),
    );
    shutdown.push(
        "native_warm_pool_observations",
        composition
            .native_warm_pools
            .clone()
            .spawn_observations(shutdown.subscribe()),
    );
    if let Some(discovery) = composition.agent_manager.as_ref().and_then(|manager| {
        composition.native_warm_pools.spawn_cold_pool_discovery(
            manager.coordinator.instance_id.clone(),
            shutdown.subscribe(),
        )
    }) {
        shutdown.push("native_cold_pool_retirements", discovery);
    }
    shutdown.push(
        "native_warm_pools",
        composition.native_warm_pools.spawn_supervised(
            shutdown.subscribe(),
            composition.workers.get("native_warm_pools"),
        ),
    );
    shutdown.push(
        "native_prepared",
        composition.native_prepared.spawn(shutdown.subscribe()),
    );
    shutdown.push(
        "agent_access",
        composition.agent_access_worker.spawn(shutdown.subscribe()),
    );
    composition
        .sandbox_lifecycle
        .spawn(shutdown, &composition.workers);
    shutdown.push(
        "agent_provenance_backfill",
        composition.provenance_backfill.spawn(shutdown.subscribe()),
    );
    if let Some(outcomes) = composition.creation_outcomes {
        shutdown.push("creation_outcomes", outcomes.spawn(shutdown.subscribe()));
    }
    composition.usage.spawn(shutdown);
    composition.usage_metrics.spawn(shutdown);
    if let Some(worker) = composition.document_reclaimer {
        shutdown.push("document_reclamation", worker.spawn(shutdown.subscribe()));
    }
}

type HttpServer = Pin<Box<dyn Future<Output = std::io::Result<()>> + Send>>;

fn http_server(
    listener: TcpListener,
    app: Router,
    max_age: Option<Duration>,
    http_signal: watch::Receiver<bool>,
) -> HttpServer {
    match max_age {
        // Bounded connection age lets long-lived clients rebalance across replicas.
        Some(age) => Box::pin(crate::http_serving::serve(
            listener,
            app,
            age,
            signalled(http_signal),
        )),
        None => Box::pin(
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(signalled(http_signal))
            .into_future(),
        ),
    }
}

fn http_result(result: std::io::Result<()>) -> Result<(), String> {
    result.map_err(|error| format!("HTTP server failed: {error}"))
}

async fn finish(
    shutdown: ShutdownCoordinator,
    server_result: Result<(), String>,
) -> Result<(), String> {
    let aborted = shutdown.drain().await;
    match (server_result, aborted) {
        (Err(error), _) => Err(error),
        (Ok(()), 0) => Ok(()),
        (Ok(()), count) => Err(format!(
            "{count} background worker or lifecycle shutdowns did not complete"
        )),
    }
}

#[cfg(test)]
async fn verify_fixture_shard_membership(mut command: tokio::process::Command, replicas: &str) {
    command
        .env("CMA_E1_PROCESS_CHILD", "shard-membership")
        .env("CHRONO_AGENT_MANAGER_REPLICAS_ENABLED", replicas);
    let output = tokio::time::timeout(Duration::from_secs(35), command.output())
        .await
        .expect("shard membership check exceeded its deadline")
        .unwrap();
    assert!(
        output.status.success(),
        "shard membership with replicas={replicas}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(test)]
async fn run_fixture_process() {
    if std::env::var("CMA_E1_PROCESS_CHILD").as_deref() != Ok("shard-membership") {
        serve().await.unwrap();
        return;
    }
    let StartupConfig::Execution(config) = StartupConfig::from_env().unwrap() else {
        panic!("fixture requires the execution composition");
    };
    let StartupComposition::Execution(composition) = StartupComposition::build(
        &config,
        #[cfg(feature = "qualification-hooks")]
        None,
    )
    .await
    .unwrap() else {
        panic!("fixture requires the execution generation");
    };
    let manager = composition.agent_manager.clone();
    let router = composition.shard_router.clone();
    let initial = router
        .snapshot(tokio::time::Instant::now())
        .map(|view| view.valid_until());
    assert_eq!(initial.is_some(), manager.is_none());
    if let Some(manager) = &manager {
        manager.activate().await.unwrap();
    }
    let mut shutdown = ShutdownCoordinator::new();
    start_workers(*composition, &mut shutdown);
    if let Some(initial_deadline) = initial {
        tokio::time::sleep_until(initial_deadline).await;
        assert!(router.snapshot(tokio::time::Instant::now()).is_some());
    } else {
        tokio::time::timeout(Duration::from_secs(5), async {
            while router.snapshot(tokio::time::Instant::now()).is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the generation must publish distributed placement");
    }
    recovery::withdraw_fixture_placement(router.clone());
    assert!(router.snapshot(tokio::time::Instant::now()).is_none());
    assert_eq!(shutdown.drain().await, 0);
    assert!(router.snapshot(tokio::time::Instant::now()).is_none());
}

#[cfg(test)]
async fn verify_schema_retry(
    db: &mongodb::Database,
    bind: &str,
    client: reqwest::Client,
    fault: mongodb::bson::Document,
    launch: impl FnOnce() -> tokio::process::Child,
) {
    use mongodb::bson::doc;
    use reqwest::StatusCode;

    let admin = db.client().database("admin");
    let armed = admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1},
            "data": fault,
        })
        .await
        .unwrap();
    let entered = armed
        .get_i64("count")
        .or_else(|_| armed.get_i32("count").map(i64::from))
        .unwrap();
    let mut process = launch();
    admin.run_command(doc! {"waitForFailPoint": "failCommand", "timesEntered": entered + 1, "maxTimeMS": 8_000})
        .await.expect("the lifecycle ledger read must reach MongoDB");
    let ready = |path| client.get(format!("http://{bind}{path}")).send();
    for path in ["/ready", "/readyz"] {
        assert_eq!(
            ready(path).await.unwrap().status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            assert!(
                process.try_wait().unwrap().is_none(),
                "schema timeout terminated the process"
            );
            if ready("/readyz").await.unwrap().status() == StatusCode::OK {
                assert_eq!(ready("/ready").await.unwrap().status(), StatusCode::OK);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("a new generation must publish readiness after the delayed schema read");
    process.kill().await.unwrap();
}

#[cfg(test)]
async fn hold_pool_recovery_for_test() -> Result<(), String> {
    use tokio::io::AsyncReadExt as _;

    let Some(peer) = std::env::var_os("CMA_E1_TEST_POOL_BARRIER") else {
        return Ok(());
    };
    let address = peer.to_str().unwrap().parse::<SocketAddr>().unwrap();
    assert!(address.ip().is_loopback());
    let mut socket = tokio::net::TcpStream::connect(address)
        .await
        .map_err(|e| e.to_string())?;
    socket.read_u8().await.map_err(|e| e.to_string())?;
    Ok(())
}
