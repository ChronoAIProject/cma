use super::*;
use reqwest::StatusCode;

#[tokio::test]
async fn cold_start_without_mongo_serves_fast_refusals_and_requires_signed_drain() {
    for (startup_health, containment) in [
        ("false", "false"),
        ("false", "true"),
        ("true", "false"),
        ("true", "true"),
    ] {
        assert_cold_start(startup_health, containment).await;
    }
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
    let app = tokio::spawn(async move {
        let settings = effective_config::Publication::empty();
        serve_on(
            listener,
            config,
            &settings,
            telemetry::task_cohort::Cache::default(),
            Instant::now(),
            #[cfg(feature = "qualification-hooks")]
            None,
        )
        .await
    });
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
