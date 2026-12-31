//! Initialize execution authority and manage the API listener.
pub(crate) mod admission;
#[cfg(test)]
mod early;
mod recovery;
pub(crate) use admission::Admission;
pub(crate) use recovery::{observe_mongo_request_error, observe_mongo_startup_error, Dependency};
#[cfg(test)]
pub(crate) use recovery::{prepare_generation_schema, supervise_fixture};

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
    startup_timing::{observe, observe_managed_machine_scope},
    telemetry, with_cors, with_request_context,
};

// Match the Gateway's longest accepted connection before draining workers.
const HTTP_DRAIN_TIMEOUT: Duration = Duration::from_secs(660);

pub(crate) fn runtime() -> tokio::runtime::Runtime {
    // Leave headroom for deeply nested request and worker futures.
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(8 * 1024 * 1024)
        .build()
        .expect("Failed building the Runtime")
}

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
    crate::runtime_request_audit::emit_started();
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
    admission: &Admission,
    shutdown: &mut ShutdownCoordinator,
) -> Result<(), String> {
    #[cfg(test)]
    hold_pool_recovery_for_test().await?;
    if admission.is_draining() {
        return Ok(());
    }
    // Warm Pool v2 starts without waiting for pool readiness; only the
    // released runtime pointer is bootstrapped before its writer is ready.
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
        observe("runtime_pointer_bootstrap", controller.bootstrap(), |_| {
            None
        })
        .await?;
        if !admission.is_draining() {
            writer_ready.send_replace(true);
            shutdown.push(
                "runtime_pointer_reconciliation",
                controller.spawn(shutdown.subscribe()),
            );
        }
    }
    Ok(())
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
    shutdown.push(
        "concurrency_settings",
        composition
            .concurrency_settings
            .refresh_concurrency(shutdown.subscribe()),
    );
    composition::activity::spawn(composition.activity_worker, shutdown);
    if let Some(refresh) = composition.runtime_switch_refresh {
        refresh.spawn(shutdown, &composition.workers);
    }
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
        shutdown.push(
            "document_reclamation",
            worker.spawn(shutdown.subscribe(), crate::shutdown::signalled),
        );
    }
    if let Some(worker) = composition.account_erasure {
        shutdown.push("account_erasure", worker.spawn(shutdown.subscribe()));
    }
    if let Some(worker) = composition.guild_launch_ending {
        shutdown.push("guild_launch_ending", worker.spawn(shutdown.subscribe()));
    }
    if let Some(worker) = composition.account_notices {
        shutdown.push("account_notices", worker.spawn(shutdown.subscribe()));
    }
    if let Some(order) = composition.notification_order {
        let signal = shutdown.subscribe();
        shutdown.push("notification_commit_order", tokio::spawn(async move {
            tokio::select! {
                _ = crate::shutdown::signalled(signal) => {}
                _ = async {
                    loop {
                        if let Err(error) = order.index_batch().await {
                            tracing::warn!(%error, "notification commit order temporarily unavailable");
                            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                        }
                    }
                } => {}
            }
        }));
    }
    if let Some(worker) = composition.credit_refresh {
        shutdown.push("credit_standing_refresh", worker.spawn(shutdown.subscribe()));
    }
    if let Some(worker) = composition.guild_work.registrations {
        shutdown.push("guild_registrations", worker.spawn(shutdown.subscribe()));
    }
    if let Some(worker) = composition.guild_work.runs {
        shutdown.push("guild_runs", worker.spawn(shutdown.subscribe()));
    }
    if let Some(worker) = composition.guild_work.intake {
        shutdown.push("guild_intake", worker.spawn(shutdown.subscribe()));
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
        Some(age) => Box::pin(cma_kit_http::serving::serve(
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
async fn verify_schema_retry(
    db: &mongodb::Database,
    bind: &str,
    client: reqwest::Client,
    fault: mongodb::bson::Document,
    output_dir: &std::path::Path,
    command: impl FnOnce() -> tokio::process::Command,
) {
    use mongodb::bson::doc;
    use reqwest::StatusCode;

    let admin = db.client().database("admin");
    let armed = admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1},
            "data": fault.clone(),
        })
        .await
        .unwrap();
    let entered = armed
        .get_i64("count")
        .or_else(|_| armed.get_i32("count").map(i64::from))
        .unwrap();
    let stdout_path = output_dir.join("schema-retry.stdout");
    let stderr_path = output_dir.join("schema-retry.stderr");
    let mut process = command()
        .env("CMA_E1_TRACE_SCHEMA_RETRY", "1")
        .stdout(std::fs::File::create(&stdout_path).unwrap())
        .stderr(std::fs::File::create(&stderr_path).unwrap())
        .spawn()
        .unwrap();
    let pid = process.id().unwrap();
    let started = Instant::now();
    admin.run_command(doc! {"waitForFailPoint": "failCommand", "timesEntered": entered + 1, "maxTimeMS": 8_000})
        .await.expect("the lifecycle ledger read must reach MongoDB");
    let ready = |path: &'static str| {
        let request = client.get(format!("http://{bind}{path}"));
        async move {
            request
                .send()
                .await
                .map(|response| response.status())
                .map_err(|error| format!("{path} transport failed: {error:#?}"))
        }
    };
    let result = async {
        for path in ["/ready", "/readyz"] {
            assert_eq!(ready(path).await?, StatusCode::SERVICE_UNAVAILABLE);
        }
        tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                if let Some(status) = process.try_wait().unwrap() {
                    return Err(format!("schema timeout terminated the process: {status}"));
                }
                if ready("/readyz").await? == StatusCode::OK {
                    assert_eq!(ready("/ready").await?, StatusCode::OK);
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .map_err(|_| {
            "a new generation must publish readiness after the delayed schema read".to_owned()
        })?
    }
    .await;
    if let Err(error) = result {
        let elapsed = started.elapsed();
        let status = tokio::time::timeout(Duration::from_secs(2), process.wait()).await;
        let exit = match status {
            Ok(Ok(status)) => status.to_string(),
            Ok(Err(error)) => format!("wait failed: {error}"),
            Err(_) => "still running after 2s".into(),
        };
        let stdout = std::fs::read(&stdout_path).unwrap();
        let stderr = std::fs::read(&stderr_path).unwrap();
        panic!(
            "schema retry arm {fault}, child PID {pid}, elapsed {elapsed:?}, {exit}: {error}\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&stdout),
            String::from_utf8_lossy(&stderr),
        );
    }
    eprintln!("schema retry arm {fault} recovered in child PID {pid}");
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
