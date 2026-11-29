use super::*;
use reqwest::StatusCode;

#[tokio::test]
async fn cold_start_without_mongo_serves_fast_refusals_and_requires_signed_drain() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    // Keep the port reserved without implementing MongoDB's wire protocol.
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
        ("CHRONO_AM_STARTUP_HEALTH_SERVING_ENABLED", "true"),
        ("CHRONO_AGENT_MANAGER_FAILURE_CONTAINMENT_ENABLED", "true"),
    ])
    .unwrap();
    let key = config
        .auth_encryption_key
        .agent_manager_signing_key(&config.deployment_id);
    let app = tokio::spawn(serve_on(
        listener,
        config,
        telemetry::task_cohort::Cache::default(),
        Instant::now(),
        #[cfg(feature = "qualification-hooks")]
        None,
    ));
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(750))
        .build()
        .unwrap();
    for (path, status) in [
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
            "{path}"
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
    let config =
        crate::config::test_fixture::configured(&[("CHRONO_MONGODB_URI", "not-a-mongo-uri")])
            .unwrap();
    assert_eq!(
        connect_probe(&config).await.unwrap_err(),
        "MongoDB startup probe configuration is invalid",
    );
}
