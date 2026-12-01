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
    let app = local.merge(gate.router());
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
    let owner_result = tokio::select! {
        biased;
        () = &mut signal => {
            gate.close();
            tokio::select! {
                result = &mut owner => result,
                result = &mut server => return http_result(result).and(owner.await),
            }
        },
        result = &mut server => {
            gate.close_for(agent_manager::DrainCause::HttpFailure);
            return http_result(result).and(owner.await)
                .and(Err("HTTP server exited before the recovery supervisor".into()));
        },
        result = &mut owner => result,
    };
    http_stop.send_replace(true);
    let limit = if owner_result.is_err() || config.features.am_failure_containment_enabled {
        shutdown::CONTAINED_HTTP_LIMIT
    } else {
        HTTP_DRAIN_TIMEOUT
    };
    owner_result.and(match timeout(limit, &mut server).await {
        Ok(result) => http_result(result),
        Err(_) => Err("HTTP server exceeded its shutdown drain deadline".into()),
    })
}

async fn supervise(
    config: &Config,
    task_cohorts: &telemetry::task_cohort::Cache,
    gate: &Gate,
    startup_started: Instant,
    #[cfg(feature = "qualification-hooks")] qualification: Option<crate::qualification::Options>,
) -> Result<(), String> {
    let topology = Dependency::default();
    let database = tokio::select! {
        biased;
        () = gate.stopped() => return Ok(()),
        result = timeout(Duration::from_secs(10), dependency::OBSERVE.scope(topology.clone(), connect_probe(config))) => {
            result.map_err(|_| "MongoDB startup configuration exceeded its deadline")??
        }
    };
    let probe = StartupProbe {
        database,
        topology,
        process_started: startup_started,
    };
    let mut number = 0;
    let mut backoff = FIRST_BACKOFF;
    while let Some(check) = await_mongo(&probe, gate, number + 1).await? {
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
            .run_command(doc! {"ping": 1})
            .selection_criteria(ReadPreference::Primary.into()),
    )
    .await
    {
        Ok(Ok(_)) => Ok(Probe::Available(crate::health::CompletedCheck::success(
            started,
        ))),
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
pub(super) fn withdraw_fixture_placement(router: Arc<agent_manager::shard_router::ShardRouter>) {
    let gate = Gate::new();
    let generation = gate::Generation::new(Router::new(), None, None, None)
        .with_execution((1, Instant::now()), router);
    assert!(gate.publish(generation));
    gate.withdraw();
}

#[cfg(test)]
mod mongo_regressions {
    use super::tests::mongo::{bind_test_address, http, until_ready, Fixture};
    use super::*;
    use axum::Json;
    use mongodb::bson::Document;
    use reqwest::StatusCode;
    use tokio::{io::AsyncWriteExt as _, net::TcpStream, task::JoinSet};

    pub(super) async fn generated_runtime_role_controls_readiness_in_both_authority_modes() {
        for authority in ["isolated", "shared-schema"] {
            let (inventory, server) = provider().await;
            for omit_ledger in [false, true] {
                let fixture = Fixture::start(0, omit_ledger).await;
                let bind = bind_test_address();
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
                            let command = fixture.command(&bind, &inventory.to_string(), authority);
                            verify_fixture_shard_membership(command, replicas).await;
                        }
                    }
                }
                fixture.cleanup().await;
            }
            server.abort();
        }
    }

    pub(super) async fn expired_mongo_membership_recovers_while_pool_work_is_held() {
        let fixture = Fixture::start(0, false).await;
        let (inventory, server) = provider().await;
        let (proxy_addr, online, forwarder) = mongo_proxy(&fixture.uri).await;
        let mut proxy_uri = url::Url::parse(&fixture.uri).unwrap();
        proxy_uri.set_host(Some("127.0.0.1")).unwrap();
        proxy_uri.set_port(Some(proxy_addr.port())).unwrap();

        let barrier = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bind = bind_test_address();
        let origin = format!("http://{bind}");
        let started = Instant::now();
        let mut process = fixture
            .command(&bind, &inventory.to_string(), "isolated")
            .env(
                "CMA_E1_TEST_POOL_BARRIER",
                barrier.local_addr().unwrap().to_string(),
            )
            .env("CHRONO_MONGODB_URI", proxy_uri.as_str())
            .spawn()
            .unwrap();
        let (mut held_pool, _) = timeout(Duration::from_secs(10), barrier.accept())
            .await
            .unwrap()
            .unwrap();
        let client = http();
        until_ready(&client, &origin, "/readyz", &mut process, started).await;
        let members = fixture
            .db
            .collection::<Document>("cma_agent_manager_members");
        let original = members.find_one(doc! {}).await.unwrap().unwrap();
        online.send_replace(false);
        timeout(Duration::from_secs(30), async {
            loop {
                assert!(
                    process.try_wait().unwrap().is_none(),
                    "temporary expiry terminated the process"
                );
                let response = client.get(format!("{origin}/readyz")).send().await.unwrap();
                if response.json::<serde_json::Value>().await.unwrap()["reason"] == "startup" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("expired membership must withdraw the generation");
        let now = dependency::profile::clock(&fixture.db).await;
        assert!(now >= *original.get_datetime("expires_at").unwrap());
        assert_eq!(
            client
                .get(format!("{origin}/livez"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );

        online.send_replace(true);
        assert_eq!(
            client
                .get(format!("{origin}/ready"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        held_pool.write_all(b"1").await.unwrap();
        let (mut replacement_pool, _) = timeout(Duration::from_secs(25), barrier.accept())
            .await
            .unwrap()
            .unwrap();
        replacement_pool.write_all(b"1").await.unwrap();
        until_ready(&client, &origin, "/readyz", &mut process, Instant::now()).await;
        let replacement = members
            .find_one(doc! {"_id":{"$ne":original.get("_id").unwrap()}})
            .await
            .unwrap()
            .expect("replacement membership has a fresh identity");
        assert!(replacement.get_datetime("expires_at").unwrap() > &now);
        process.kill().await.unwrap();
        forwarder.abort();
        server.abort();
        fixture.cleanup().await;
    }

    pub(super) async fn provider() -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new().fallback(|| async {
            Json(serde_json::json!({"apiVersion":"v1","kind":"List","metadata":{},"items":[]}))
        });
        (
            address,
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() }),
        )
    }

    async fn mongo_proxy(
        uri: &str,
    ) -> (SocketAddr, watch::Sender<bool>, tokio::task::JoinHandle<()>) {
        let direct = url::Url::parse(uri).unwrap();
        let backend = (
            direct.host_str().unwrap().to_owned(),
            direct.port().unwrap(),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (online, state) = watch::channel(true);
        let forwarder = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    client = listener.accept() => {
                        let (mut client, _) = client.unwrap();
                        let mut state = state.clone();
                        if *state.borrow() {
                            let backend = backend.clone();
                            connections.spawn(async move {
                                let mut server = TcpStream::connect(backend).await.unwrap();
                                tokio::select! {
                                    biased;
                                    _ = state.wait_for(|online| !*online) => (),
                                    _ = tokio::io::copy_bidirectional(&mut client, &mut server) => (),
                                }
                            });
                        }
                    }
                    _ = connections.join_next(), if !connections.is_empty() => (),
                };
            }
        });
        (address, online, forwarder)
    }
}
