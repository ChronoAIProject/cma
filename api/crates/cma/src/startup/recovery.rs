//! Own the public listener independently of any Mongo-backed service generation.
mod dependency;
mod gate;
mod generation;

pub(crate) use dependency::{observe_mongo_request_error, observe_mongo_startup_error, Dependency};

use super::*;
use axum::{routing::get, Router};
use gate::Gate;
use mongodb::{bson::doc, options::ReadPreference};
use tokio::time::{timeout, timeout_at, Instant as Clock};

const FIRST_BACKOFF: Duration = Duration::from_millis(250);
const MAX_BACKOFF: Duration = Duration::from_secs(4);
const PROBE_SELECTION: Duration = Duration::from_secs(2);
const PRESTOP_LIMIT: Duration = Duration::from_secs(23);

fn recovery_enabled(config: &Config) -> bool {
    config.features.am_startup_health_serving && config.features.am_failure_containment_enabled
}

pub(super) async fn serve(
    config: Config,
    task_cohorts: telemetry::task_cohort::Cache,
    startup_started: Instant,
    #[cfg(feature = "qualification-hooks")] qualification: Option<crate::qualification::Options>,
) -> Result<(), String> {
    let listener = bind(config.bind).await?;
    serve_on(
        listener,
        config,
        task_cohorts,
        startup_started,
        #[cfg(feature = "qualification-hooks")]
        qualification,
    )
    .await
}

#[cfg(test)]
pub(crate) use tests::prepare_generation_schema;

#[cfg(test)]
pub(crate) async fn supervise_fixture(
    config: &Config,
    listener: TcpListener,
) -> Result<(), String> {
    serve_on(
        listener,
        config.clone(),
        telemetry::task_cohort::Cache::default(),
        Instant::now(),
        #[cfg(feature = "qualification-hooks")]
        None,
    )
    .await
}

async fn serve_on(
    listener: TcpListener,
    config: Config,
    task_cohorts: telemetry::task_cohort::Cache,
    startup_started: Instant,
    #[cfg(feature = "qualification-hooks")] qualification: Option<crate::qualification::Options>,
) -> Result<(), String> {
    let gate = Gate::new();
    let mut local = Router::new()
        .route("/live", get(crate::health::liveness))
        .route("/livez", get(crate::health::liveness))
        .merge(crate::health::build_info_router());
    if config.agent_manager_replicas.is_some() {
        let drain = gate.clone();
        local = local.merge(agent_manager::relay::process_drain(
            config
                .auth_encryption_key
                .agent_manager_signing_key(&config.deployment_id),
            move || {
                let drain = drain.clone();
                Box::pin(async move { drain.drain().await })
            },
        ));
    }
    let app = local.merge(gate.router_for(&config.auth_mode));
    listening(&config);
    let (http_stop, http_signal) = watch::channel(false);
    let mut server = http_server(listener, app, config.http_connection_max_age, http_signal);
    let owner = async {
        let result = supervise(
            &config,
            &task_cohorts,
            &gate,
            startup_started,
            #[cfg(feature = "qualification-hooks")]
            qualification,
        )
        .await;
        gate.close();
        gate.drained(&result);
        result
    };
    tokio::pin!(owner);
    let signal = shutdown::shutdown_signal();
    tokio::pin!(signal);
    let (owner_result, completed_http) = tokio::select! {
        biased;
        () = &mut signal => {
            gate.close();
            http_stop.send_replace(true);
            tokio::select! {
                result = &mut owner => (result, None),
                result = &mut server => (owner.await, Some(http_result(result))),
            }
        },
        result = &mut server => {
            gate.close_for(agent_manager::DrainCause::HttpFailure);
            return http_result(result).and(owner.await)
                .and(Err("HTTP server exited before the recovery supervisor".into()));
        },
        result = &mut owner => (result, None),
    };
    http_stop.send_replace(true);
    let http = match completed_http {
        Some(result) => result,
        None => {
            let limit = shutdown::CONTAINED_HTTP_LIMIT;
            match timeout(limit, &mut server).await {
                Ok(result) => http_result(result),
                Err(_) => Err("HTTP server exceeded its shutdown drain deadline".into()),
            }
        }
    };
    owner_result.and(http)
}

async fn supervise(
    config: &Config,
    task_cohorts: &telemetry::task_cohort::Cache,
    gate: &Gate,
    startup_started: Instant,
    #[cfg(feature = "qualification-hooks")] qualification: Option<crate::qualification::Options>,
) -> Result<(), String> {
    let topology = Dependency::default();
    let mut number = 0;
    let mut backoff = FIRST_BACKOFF;
    loop {
        // A failed or timed-out schema check can drop in-flight reads on this
        // pool. Start each generation with a fresh probe client so its first
        // check is independent of the previous generation's outstanding reads.
        let database = tokio::select! {
            biased;
            () = gate.stopped() => return Ok(()),
            () = topology.failed() => return Err("MongoDB startup topology is incompatible".into()),
            result = timeout(Duration::from_secs(10), dependency::OBSERVE.scope(topology.clone(), connect_probe(config))) => {
                result.map_err(|_| "MongoDB startup configuration exceeded its deadline")??
            }
        };
        let probe = StartupProbe {
            database,
            topology: topology.clone(),
            process_started: startup_started,
        };
        let Some(check) = await_mongo(&probe, gate, number + 1).await? else {
            break;
        };
        number += 1;
        tracing::info!(
            generation = number,
            phase = "building",
            "Agent Manager service generation"
        );
        let result = generation::serve(
            config,
            gate,
            task_cohorts,
            &probe,
            generation::Attempt {
                check,
                number,
                started: startup_started,
            },
            #[cfg(feature = "qualification-hooks")]
            qualification.clone(),
        )
        .await;
        match result? {
            generation::Outcome::Stopped => return Ok(()),
            generation::Outcome::Retry if recovery_enabled(config) => {
                tracing::info!(
                    generation = number,
                    phase = "retry",
                    "Agent Manager service generation"
                );
                if !retry_delay(gate, backoff).await {
                    break;
                }
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
            generation::Outcome::Retry => {
                return Err("MongoDB became unavailable during startup".into())
            }
        }
    }
    Ok(())
}

async fn connect_probe(config: &Config) -> Result<mongodb::Database, String> {
    crate::store::mongo::MongoReadiness::startup_database(
        &config.mongodb_uri,
        &config.mongodb_database,
        PROBE_SELECTION,
    )
    .await
    .map_err(|_| "MongoDB startup probe configuration is invalid".into())
}

struct StartupProbe {
    database: mongodb::Database,
    topology: Dependency,
    process_started: Instant,
}

enum Probe {
    Available(crate::health::CompletedCheck),
    Temporary,
}

async fn check_primary(probe: &mongodb::Database) -> Result<Probe, String> {
    let started = Clock::now();
    // Server selection has its own deadline. An unanswered command is
    // abandoned as unclassified so it cannot cause endless cold-start retries.
    match timeout(
        Duration::from_secs(3),
        probe
            .run_command(doc! {"hello": 1})
            .selection_criteria(ReadPreference::Primary.into()),
    )
    .await
    {
        // A direct connection can ping a secondary despite Primary selection.
        // Do not enter single-use registration while it is still read-only.
        Ok(Ok(reply)) => match reply.get_bool("isWritablePrimary") {
            Ok(true) => Ok(Probe::Available(crate::health::CompletedCheck::success(
                started,
            ))),
            Ok(false) => Ok(Probe::Temporary),
            Err(_) => Err("MongoDB startup probe did not confirm primary status".into()),
        },
        Ok(Err(error)) if dependency::temporary(&error) => Ok(Probe::Temporary),
        _ => Err("MongoDB startup probe did not establish a usable dependency".into()),
    }
}

async fn await_mongo(
    probe: &StartupProbe,
    gate: &Gate,
    generation: u64,
) -> Result<Option<crate::health::CompletedCheck>, String> {
    let mut backoff = FIRST_BACKOFF;
    let started = Clock::now();
    loop {
        let check = tokio::select! {
            biased;
            () = gate.stopped() => return Ok(None),
            () = probe.topology.failed() => return Err("MongoDB startup topology is incompatible".into()),
            check = check_primary(&probe.database) => check?,
        };
        if let Probe::Available(check) = check {
            metrics::histogram!("cma_startup_prerequisite_seconds", "prerequisite" => "mongo_ping", "outcome" => "confirmed")
                .record(check.started.elapsed().as_secs_f64());
            tracing::info!(
                generation,
                phase = "mongo_ping",
                elapsed_ms = probe.process_started.elapsed().as_millis(),
                duration_ms = check.started.elapsed().as_millis(),
                process_id = std::process::id(),
                "Agent Manager startup prerequisite confirmed"
            );
            return Ok(Some(check));
        }
        tracing::info!(
            generation,
            reason = "mongo_selection",
            elapsed_ms = started.elapsed().as_millis(),
            retry_ms = backoff.as_millis(),
            "Agent Manager waiting for MongoDB"
        );
        if !retry_delay(gate, backoff).await {
            return Ok(None);
        }
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

async fn retry_delay(gate: &Gate, backoff: Duration) -> bool {
    tokio::select! {
        biased;
        () = gate.stopped() => false,
        () = tokio::time::sleep(backoff) => true,
    }
}

fn prerequisite(name: &'static str, generation: u64, startup_started: Instant, began: Clock) {
    let duration = began.elapsed();
    metrics::histogram!("cma_startup_prerequisite_seconds", "prerequisite" => name, "outcome" => "confirmed")
        .record(duration.as_secs_f64());
    tracing::info!(
        generation,
        process_id = std::process::id(),
        phase = name,
        duration_ms = duration.as_millis(),
        elapsed_ms = startup_started.elapsed().as_millis(),
        "Agent Manager startup prerequisite confirmed"
    );
}

fn first_ready(startup: Option<(u64, Instant)>, observed: &std::sync::atomic::AtomicBool) {
    let Some((generation, started)) = startup else {
        return;
    };
    if observed.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }

    metrics::histogram!("cma_startup_ready_seconds", "outcome" => "http_200")
        .record(started.elapsed().as_secs_f64());
    tracing::info!(
        generation,
        process_id = std::process::id(),
        phase = "first_ready_200",
        elapsed_ms = started.elapsed().as_millis(),
        "Agent Manager produced its first readiness response"
    );
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod membership_test;

#[cfg(test)]
pub(super) fn withdraw_fixture_placement(router: Arc<agent_manager::shard_router::ShardRouter>) {
    let gate = Gate::new();
    let generation = gate::Generation::new(Router::new(), None, None, None)
        .with_execution((1, Instant::now()), router);
    assert!(gate.publish(generation));
    gate.withdraw();
}

#[cfg(test)]
mod mongo_regressions {
    pub(super) use super::membership_test::expired_mongo_membership_recovers_while_pool_work_is_held;
    use super::tests::mongo::{ChildListener, http, until_ready, Fixture};
    use super::*;
    use axum::Json;
    use reqwest::StatusCode;

    pub(super) async fn generated_runtime_role_controls_readiness_in_both_authority_modes() {
        for authority in ["isolated", "shared-schema"] {
            let (inventory, server) = provider().await;
            for omit_ledger in [false, true] {
                let fixture = Fixture::start(0, omit_ledger).await;
                let reservation = ChildListener::reserve(std::net::Ipv4Addr::LOCALHOST.into());
                let bind = reservation.address.to_string();
                let origin = format!("http://{bind}");
                let started = Instant::now();
                let mut process = fixture.launch(&bind, &inventory.to_string(), authority);
                if omit_ledger {
                    let http = http();
                    let mut saw_refusal = false;
                    timeout(Duration::from_secs(10), async {
                        while process.try_wait().unwrap().is_none() {
                            if let Ok(reply) = http.get(format!("{origin}/readyz")).send().await {
                                assert_eq!(reply.status(), StatusCode::SERVICE_UNAVAILABLE);
                                saw_refusal = true;
                            }
                            tokio::time::sleep(Duration::from_millis(10)).await;
                        }
                    })
                    .await
                    .unwrap();
                    let result = process.wait_with_output().await.unwrap();
                    assert!(saw_refusal && !result.status.success());
                    let evidence = String::from_utf8_lossy(&result.stderr);
                    assert!(
                        evidence.contains("credential is not isolated to its schema")
                            || evidence
                                .contains("credential lacks the required database authority")
                    );
                } else {
                    until_ready(&http(), &origin, "/readyz", &mut process, started).await;
                    process.kill().await.unwrap();
                    if authority == "isolated" {
                        for replicas in ["true", "false"] {
                            tests::verify_shard_membership(&fixture, &bind, authority, replicas)
                                .await;
                        }
                    }
                }
                fixture.cleanup().await;
            }
            server.abort();
        }
    }

    pub(super) async fn provider() -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new().fallback(|uri: axum::http::Uri| async move {
            Json(tests::mongo::inventory_stub::provider_response(uri.path()))
        });
        (
            address,
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() }),
        )
    }
}
