use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
async fn invalid_challenge_responses_stop_before_the_action_request() {
    let fixture = Fixture::new(true).await;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let valid = serde_json::json!({
        "incarnation": vec![1; 16], "challenge": vec![2; 16], "expires_at": now + 25,
    });
    let mut cases = vec![
        (StatusCode::UNAUTHORIZED, valid.to_string()),
        (StatusCode::FOUND, valid.to_string()),
        (StatusCode::OK, "x".repeat(1025)),
        (StatusCode::OK, "malformed".into()),
    ];
    for (field, value) in [
        ("incarnation", serde_json::json!(vec![0; 16])),
        ("challenge", serde_json::json!(vec![0; 16])),
        ("challenge", serde_json::json!(vec![2; 15])),
        ("expires_at", serde_json::json!(now - 1)),
        ("expires_at", serde_json::json!(now + 1000)),
        ("unknown", serde_json::json!(true)),
    ] {
        let mut payload = valid.clone();
        payload[field] = value;
        cases.push((StatusCode::OK, payload.to_string()));
    }
    for (status, payload) in cases {
        let actions = Arc::new(AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new()
            .route(
                "/internal/replicas/drain/challenge",
                post(move || {
                    let payload = payload.clone();
                    async move { (status, [("location", DRAIN)], payload) }
                }),
            )
            .route(
                DRAIN,
                post({
                    let actions = actions.clone();
                    move || {
                        actions.fetch_add(1, Ordering::SeqCst);
                        async { StatusCode::NO_CONTENT }
                    }
                }),
            );
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut command = fixture.command();
        command.args(["--replica-drain", "--target-url", &target]);
        let output = run(command).await;
        task.abort();
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains("operator challenge unavailable"));
        assert_eq!(actions.load(Ordering::SeqCst), 0);
    }
}
