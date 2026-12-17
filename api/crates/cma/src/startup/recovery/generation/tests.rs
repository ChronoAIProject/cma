use super::preflight::{before_activation, verify_provider};
use super::*;
use reqwest::StatusCode;

#[tokio::test(start_paused = true)]
async fn provider_readiness_times_out_without_a_verified_transport() {
    let dependency = Dependency::default();
    let started = Clock::now();
    let result = verify_provider(&dependency, std::future::pending()).await;
    assert_eq!(started.elapsed(), Duration::from_secs(4));
    assert_eq!(
        result.unwrap_err(),
        "Agent Manager readiness prerequisites expired before publication"
    );
    assert!(!dependency.has_failed());
}

#[tokio::test(start_paused = true)]
async fn slow_provider_finishes_the_same_checks_and_shares_only_the_remaining_time() {
    let dependency = Dependency::default();
    let mut stages = Vec::new();
    let started = Clock::now();
    let remaining = verify_provider(&dependency, async {
        stages.push("first");
        tokio::time::sleep(Duration::from_millis(1500)).await;
        stages.push("second");
        tokio::time::sleep(Duration::from_millis(1600)).await;
        stages.push("verified");
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(stages, ["first", "second", "verified"]);
    assert_eq!(remaining, Duration::from_millis(900));
    let service = gate::Generation::new(Router::new(), None, None, Some(dependency.clone()));
    assert!(wait_for_readiness(&service, &dependency, remaining)
        .await
        .is_err());
    assert_eq!(started.elapsed(), Duration::from_secs(4));
}

#[tokio::test(start_paused = true)]
async fn delayed_provider_wake_uses_elapsed_time_even_when_the_result_is_ready() {
    for (delay_ms, expected) in [
        (2100, Ok(Duration::from_millis(1900))),
        (4000, Err(PREREQUISITE_TIMEOUT.to_owned())),
        (4100, Err(PREREQUISITE_TIMEOUT.to_owned())),
    ] {
        let dependency = Dependency::default();
        let (sender, receiver) = tokio::sync::oneshot::channel::<()>();
        let mut check = std::pin::pin!(verify_provider(&dependency, async move {
            receiver.await.map_err(|_| "cancelled".to_owned())
        }));
        assert!(futures_util::poll!(check.as_mut()).is_pending());
        tokio::time::advance(Duration::from_millis(delay_ms)).await;
        sender.send(()).unwrap();
        assert_eq!(check.await, expected);
        assert!(!dependency.has_failed());
    }
}

#[tokio::test(start_paused = true)]
async fn a_slow_explicit_provider_rejection_still_fails_immediately() {
    let dependency = Dependency::default();
    let started = Clock::now();
    let result = verify_provider(&dependency, async {
        tokio::time::sleep(Duration::from_millis(2300)).await;
        Err("provider rejected".into())
    })
    .await;
    assert_eq!(result.unwrap_err(), "provider rejected");
    assert_eq!(started.elapsed(), Duration::from_millis(2300));
    assert!(dependency.has_failed());
}

#[tokio::test(start_paused = true)]
async fn closing_the_gate_cancels_a_slow_provider_check_before_activation() {
    let dependency = Dependency::default();
    let gate = Gate::new();
    let (sender, receiver) = tokio::sync::oneshot::channel::<()>();
    let started = Clock::now();
    let shutdown = async {
        tokio::time::sleep(Duration::from_millis(2500)).await;
        gate.close();
    };
    let topology = Dependency::default();
    let check = before_activation(&gate, &dependency, &topology, async move {
        receiver.await.map_err(|_| "cancelled".to_owned())
    });
    let (result, ()) = tokio::join!(check, shutdown);
    assert_eq!(result.unwrap(), None);
    assert_eq!(started.elapsed(), Duration::from_millis(2500));
    assert!(sender.is_closed());
    assert!(!dependency.has_failed());
}

#[tokio::test(start_paused = true)]
async fn concurrent_shutdown_or_dependency_failure_prevents_activation() {
    let dependency = Dependency::default();
    let gate = Gate::new();
    let topology = Dependency::default();
    let completed = before_activation(&gate, &dependency, &topology, async {
        gate.close();
        Ok(())
    })
    .await;
    assert_eq!(completed.unwrap(), None);

    let gate = Gate::new();
    topology.incompatible();
    let failed = before_activation(&gate, &dependency, &topology, async {
        panic!("provider should not run after a dependency failure");
    })
    .await;
    assert!(failed.unwrap_err().contains("incompatible"));

    for fail_topology in [true, false] {
        let topology = Dependency::default();
        let dependency = Dependency::default();
        let failed = before_activation(&gate, &dependency, &topology, async {
            let failed = if fail_topology {
                &topology
            } else {
                &dependency
            };
            failed.incompatible();
            Ok(())
        })
        .await;
        assert!(failed.unwrap_err().contains("incompatible"));
    }
}

#[tokio::test(start_paused = true)]
async fn provider_readiness_preserves_rejection_and_rechecks_store_health() {
    let dependency = Dependency::default();
    let rejected = verify_provider(&dependency, async { Err("provider rejected".into()) }).await;
    assert_eq!(rejected.unwrap_err(), "provider rejected");
    assert!(dependency.has_failed());

    let dependency = Dependency::default();
    let service = gate::Generation::new(Router::new(), None, None, Some(dependency.clone()));
    let started = Clock::now();
    let remaining = verify_provider(&dependency, async {
        tokio::time::sleep(PREREQUISITE_LIMIT / 2).await;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(remaining, PREREQUISITE_LIMIT / 2);
    let result = wait_for_readiness(&service, &dependency, remaining).await;
    assert!(result.is_err());
    assert_eq!(started.elapsed(), PREREQUISITE_LIMIT);
}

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
        std::future::pending::<Result<(), String>>(),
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
    shutdown.push(
        "fixture",
        tokio::spawn(async move {
            let _ = (&mut worker).await;
        }),
    );
    let owner = async {
        gate.stopped().await;
        let result = teardown(&config, &gate, service, None, shutdown).await;
        gate.drained(&result);
    };
    let starting = Clock::now();
    let ((), result) = tokio::join!(owner, gate.drain());
    handle.abort();
    if let Some(delay) = worker_delay {
        result.unwrap();
        assert_eq!(starting.elapsed(), delay);
    } else {
        assert_eq!(
            result.unwrap_err(),
            "Agent Manager shutdown did not confirm drain"
        );
        assert_eq!(starting.elapsed(), Duration::from_secs(5));
    }
}

#[tokio::test(start_paused = true)]
async fn ordinary_sigterm_allows_a_thirty_second_request_with_containment_off() {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
        routing::get,
    };
    use tower::ServiceExt as _;

    let config = crate::config::test_fixture::configured(&[]).unwrap();
    let gate = Gate::new();
    let response_delay = Duration::from_secs(30);
    let router = Router::new().route(
        "/stream",
        get(move || async move {
            tokio::time::sleep(response_delay).await;
            "complete"
        }),
    );
    let generation = gate::Generation::new(router, None, None, None);
    assert!(gate.publish(generation.clone()));
    let request = async {
        gate.router()
            .oneshot(Request::get("/stream").body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    };
    let owner = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        gate.close();
        teardown(&config, &gate, generation, None, ShutdownCoordinator::new()).await
    };
    let starting = Clock::now();
    let (status, cleanup) = tokio::join!(request, owner);
    assert_eq!(status, StatusCode::OK);
    cleanup.unwrap();
    assert_eq!(starting.elapsed(), response_delay);
}

#[tokio::test(start_paused = true)]
async fn first_publication_admits_before_catch_up_and_rejects_fatal_worker_loss() {
    use crate::worker_supervision::{self, Workers};

    let gate = Gate::new();
    let workers = Workers::new();
    let app = Router::new().route("/probe", get(|| async { "admitted" }));
    let generation = gate::Generation::new(app, None, None, None);
    let waiting = workers.snapshot();
    assert!(waiting
        .iter()
        .any(|worker| worker.required && !worker.available()));
    assert!(gate.publish(generation));
    assert_eq!(response(&gate, "/probe").await, axum::http::StatusCode::OK);

    let (stop, shutdown) = watch::channel(false);
    let worker = worker_supervision::spawn(
        (),
        workers.get("agents"),
        shutdown,
        |_, _, _| Box::pin(async {}),
        |_| Box::pin(async {}),
    );
    timeout(Duration::from_secs(20), wait_for_worker_failure(&workers))
        .await
        .expect("repeated worker exit must become terminal");
    gate.withdraw();
    assert_eq!(
        response(&gate, "/probe").await,
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
    );
    stop.send_replace(true);
    worker.await.unwrap();
}

#[tokio::test]
async fn drain_during_publish_cannot_reopen_generation() {
    let gate = Gate::new();
    let generation = gate::Generation::new(
        Router::new()
            .route("/ready", get(crate::health::liveness))
            .route("/readyz", get(crate::health::liveness)),
        None,
        None,
        None,
    );
    let (activated, pending) = tokio::sync::oneshot::channel();
    let publish = tokio::spawn({
        let gate = gate.clone();
        let generation = generation.clone();
        async move {
            pending.await.unwrap();
            gate.publish(generation)
        }
    });
    gate.close_for(DrainCause::PreStop);
    activated.send(()).unwrap();
    assert!(!publish.await.unwrap());
    gate.withdraw();
    assert!(!gate.publish(generation));
    for path in ["/ready", "/readyz"] {
        assert_eq!(
            response(&gate, path).await,
            axum::http::StatusCode::SERVICE_UNAVAILABLE
        );
    }
}

#[tokio::test]
async fn deferred_warmup_keeps_execution_available_until_a_fatal_failure() {
    let gate = Gate::new();
    let dependency = Dependency::default();
    dependency.checked(Clock::now(), true);
    let mut openapi = OpenApi::default();
    let app = layer1_public::rest::router()
        .route("/livez", get(crate::health::liveness))
        .route("/ready", get(crate::health::liveness))
        .route("/readyz", get(crate::health::liveness))
        .route("/api/v1/sandboxes", get(|| async { "admitted" }));
    let service = gate::Generation::new(openapi.protect(app), None, None, Some(dependency.clone()));
    assert!(gate.publish(service.clone()));

    let (started, running) = tokio::sync::oneshot::channel();
    let (release, held) = tokio::sync::oneshot::channel();
    openapi.start(dependency.clone(), move || {
        started.send(()).unwrap();
        held.blocking_recv().unwrap();
        panic!("warmup failed");
    });
    running.await.unwrap();
    for path in ["/livez", "/ready", "/readyz", "/api/v1/sandboxes"] {
        assert_eq!(response(&gate, path).await, StatusCode::OK);
    }
    for path in ["/openapi.json", "/agent-manager/openapi.json"] {
        assert_eq!(response(&gate, path).await, StatusCode::SERVICE_UNAVAILABLE);
    }

    // Membership loss has chosen recovery while the cache work is still held.
    assert!(!dependency.has_failed());
    gate.withdraw();
    let deadline = Clock::now() + PRESTOP_LIMIT;
    let release = async {
        tokio::task::yield_now().await;
        release.send(()).unwrap();
    };
    let (joined, ()) = tokio::join!(openapi.join(deadline), release);
    assert_eq!(
        joined.unwrap_err(),
        "OpenAPI cache initialization failed: warmup failed"
    );
    assert!(dependency.has_failed());
    dependency.checked(Clock::now(), true);
    assert!(!gate.publish(service));
    for path in ["/ready", "/readyz", "/api/v1/sandboxes"] {
        assert_eq!(response(&gate, path).await, StatusCode::SERVICE_UNAVAILABLE);
    }
}

#[tokio::test(start_paused = true)]
async fn held_openapi_prevents_confirming_generation_drain() {
    assert_held_openapi_drain("true", DrainCause::PreStop).await;
    assert_held_openapi_drain("false", DrainCause::Shutdown).await;
}

async fn assert_held_openapi_drain(containment: &str, cause: DrainCause) {
    let config = crate::config::test_fixture::configured(&[(
        "CHRONO_AGENT_MANAGER_FAILURE_CONTAINMENT_ENABLED",
        containment,
    )])
    .unwrap();
    let gate = Gate::new();
    let mut openapi = OpenApi::default();
    let service = gate::Generation::new(openapi.protect(Router::new()), None, None, None);
    assert!(gate.publish(service.clone()));
    let (started, running) = tokio::sync::oneshot::channel();
    let (release, held) = tokio::sync::oneshot::channel();
    openapi.start(Dependency::default(), move || {
        started.send(()).unwrap();
        held.blocking_recv().unwrap();
    });
    running.await.unwrap();
    gate.close_for(cause);
    let draining = drain::teardown_with_openapi(
        &config,
        &gate,
        service.clone(),
        None,
        ShutdownCoordinator::new(),
        &mut openapi,
    );
    let expire = async {
        tokio::time::advance(PRESTOP_LIMIT).await;
    };
    let (drained, ()) = tokio::join!(draining, expire);
    // Release the real blocking task so the test runtime can shut down.
    release.send(()).unwrap();
    assert!(
        drained.is_err(),
        "held initialization must leave drain unconfirmed"
    );
    assert!(!gate.publish(service));
    for path in ["/ready", "/readyz"] {
        assert_eq!(response(&gate, path).await, StatusCode::SERVICE_UNAVAILABLE);
    }
}

async fn response(gate: &Gate, path: &str) -> axum::http::StatusCode {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt as _;
    gate.router()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn unusable_mongo_configuration_returns_a_terminal_error() {
    let config = crate::config::test_fixture::configured(&[(
        "CHRONO_MONGODB_URI",
        "mongodb://localhost/?maxPoolSize=not-a-size",
    )])
    .unwrap();
    assert_eq!(
        connect_probe(&config).await.unwrap_err(),
        "MongoDB startup probe configuration is invalid",
    );
}

#[tokio::test]
async fn cold_start_without_mongo_serves_fast_refusals_and_requires_signed_drain() {
    tokio::task::LocalSet::new()
        .run_until(async {
            for (startup_health, containment) in [
                ("false", "false"),
                ("false", "true"),
                ("true", "false"),
                ("true", "true"),
            ] {
                assert_cold_start(startup_health, containment).await;
            }
        })
        .await;
}

async fn assert_cold_start(startup_health: &str, containment: &str) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    // Accept the MongoDB connection and leave its handshake pending.
    let unavailable_mongo = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mongo_uri = format!(
        "mongodb://{}/?directConnection=true",
        unavailable_mongo.local_addr().unwrap(),
    );
    let origin = format!("http://{address}");
    let config = crate::config::test_fixture::configured(&[
        ("CHRONO_MONGODB_URI", &mongo_uri),
        ("CHRONO_AGENT_MANAGER_REPLICAS_ENABLED", "true"),
        ("CHRONO_AGENT_MANAGER_RELAY_ADDRESS", &origin),
        ("CHRONO_AM_STARTUP_HEALTH_SERVING_ENABLED", startup_health),
        (
            "CHRONO_AGENT_MANAGER_FAILURE_CONTAINMENT_ENABLED",
            containment,
        ),
    ])
    .unwrap();
    let key = config
        .auth_encryption_key
        .agent_manager_signing_key(&config.deployment_id);
    let app = tokio::task::spawn_local(super::super::serve_on(
        listener,
        config,
        telemetry::task_cohort::Cache::default(),
        Instant::now(),
        #[cfg(feature = "qualification-hooks")]
        None,
    ));
    let (_stalled_connection, _) = timeout(Duration::from_secs(5), unavailable_mongo.accept())
        .await
        .expect("MongoDB connection during boot")
        .unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    for (path, status) in [
        ("/live", StatusCode::OK),
        ("/livez", StatusCode::OK),
        ("/ready", StatusCode::SERVICE_UNAVAILABLE),
        ("/readyz", StatusCode::SERVICE_UNAVAILABLE),
        ("/api/v1/agents", StatusCode::SERVICE_UNAVAILABLE),
        ("/api/v1/agents/fixture", StatusCode::SERVICE_UNAVAILABLE),
        (
            "/api/v1/agent-lifecycle/fixture",
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        ("/api/v1/sandboxes", StatusCode::SERVICE_UNAVAILABLE),
    ] {
        assert_eq!(
            client
                .get(format!("{origin}{path}"))
                .send()
                .await
                .unwrap()
                .status(),
            status,
            "{path} with startup health serving {startup_health} and failure containment {containment}"
        );
    }
    let path = format!("{origin}{}", agent_manager::relay::DRAIN);
    assert_eq!(
        client.post(&path).send().await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .get(format!("{origin}/livez"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    if startup_health != "true" || containment != "true" {
        app.abort();
        assert!(app.await.unwrap_err().is_cancelled());
        return;
    }
    let headers = agent_manager::relay::signed_drain_headers(key).unwrap();
    assert_eq!(
        client
            .post(path)
            .headers(headers)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NO_CONTENT
    );
    timeout(Duration::from_secs(2), app)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn contained_sigterm_acknowledges_joined_custody_within_twenty_five_seconds() {
    assert_contained_sigterm(true).await;
}

#[tokio::test(start_paused = true)]
async fn contained_sigterm_refuses_unconfirmed_request_custody_at_its_deadline() {
    assert_contained_sigterm(false).await;
}

async fn assert_contained_sigterm(release: bool) {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt as _;

    let config = crate::config::test_fixture::configured(&[(
        "CHRONO_AGENT_MANAGER_FAILURE_CONTAINMENT_ENABLED",
        "true",
    )])
    .unwrap();
    let gate = Gate::new();
    let generation = gate::Generation::new(
        Router::new().route("/stream", get(|| async { "held" })),
        None,
        None,
        None,
    );
    assert!(gate.publish(generation.clone()));
    let response = gate
        .router()
        .oneshot(Request::get("/stream").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let started = Clock::now();
    gate.close();
    let owner = async {
        let result = teardown(&config, &gate, generation, None, ShutdownCoordinator::new()).await;
        (started.elapsed(), result)
    };
    let client = async {
        // Finish well after readiness has been withdrawn.
        tokio::time::sleep(if release {
            Duration::from_secs(3)
        } else {
            PRESTOP_LIMIT
        })
        .await;
        for path in ["/ready", "/readyz"] {
            assert_eq!(
                self::response(&gate, path).await,
                StatusCode::SERVICE_UNAVAILABLE
            );
        }
        if !release {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        drop(response);
    };
    let ((elapsed, result), ()) = tokio::join!(owner, client);
    if release {
        result.unwrap();
        assert!((Duration::from_secs(3)..=Duration::from_secs(25)).contains(&elapsed));
    } else {
        assert_eq!(result.unwrap_err(), "Generation requests did not quiesce");
        assert_eq!(elapsed, Duration::from_secs(8));
    }
}

pub(in crate::startup::recovery) fn test_runtime_role(
    database: &str,
    omit_ledger: bool,
) -> mongodb::bson::Document {
    use cma_service_migrations::atomic_lifecycle as migration;

    use mongodb::bson::Document;

    fn collection(grant: &Document) -> Option<&str> {
        grant
            .get_document("resource")
            .ok()?
            .get_str("collection")
            .ok()
    }
    let mut role = crate::store::isolation::replicas::role(database, true);
    let privileges = role.get_array_mut("privileges").unwrap();
    for (namespace, required) in [
        (migration::LEDGER, "find"),
        (migration::OUTBOX_DEBTS, "listIndexes"),
        ("agent_log", "listIndexes"),
    ] {
        assert!(
            privileges.iter().any(|entry| {
                let grant = entry.as_document().unwrap();
                let actions = grant.get_array("actions").unwrap();
                collection(grant) == Some(namespace)
                    && actions
                        .iter()
                        .any(|action| action.as_str() == Some(required))
            }),
            "generated runtime role must grant {required} on {namespace}"
        );
    }
    if omit_ledger {
        privileges.retain_mut(|entry| {
            let grant = entry.as_document_mut().unwrap();
            if collection(grant) != Some(migration::LEDGER) {
                return true;
            }
            let actions = grant.get_array_mut("actions").unwrap();
            actions.retain(|action| action.as_str() != Some("find"));
            !actions.is_empty()
        });
    }
    role
}

pub(in crate::startup::recovery) fn bind_test_address() -> String {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .to_string()
}

pub(in crate::startup::recovery) fn paused_lifecycle(id: &str) -> mongodb::bson::Document {
    use layer2_core::sandbox::SandboxHome;
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};
    use mongodb::bson::{doc, serialize_to_document};

    let mut home = SandboxHome::reserve(
        &layer2_core::SandboxId(id.into()),
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture".into(),
            capacity_gib: 64,
            template_name: "fixture-seed".into(),
            template_generation: "creation".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: format!("fixture-home-{id}"),
        storage_generation: "creation".into(),
    })
    .unwrap();
    let home_identity = home.attachment().unwrap().identity().unwrap();
    doc! {
        "next_authority": 1_i64,
        "home": serialize_to_document(&home).unwrap(),
        "home_recovery": { "home_identity": home_identity, "source_generation": 1_i64 },
        "runtime_generation_high_water": 1_i64,
    }
}
