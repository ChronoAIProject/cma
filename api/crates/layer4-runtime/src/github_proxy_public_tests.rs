use super::*;

fn public_plan(generation: Option<u64>) -> CredentialPlan {
    CredentialPlan {
        github_public_only: true,
        value: RuntimeCredential::new(format!("fixture-runtime-generation-{generation:?}")),
        custody_generation: generation,
        github_route: None,
    }
}

#[tokio::test]
async fn public_github_read_requires_current_generation_and_no_selected_route() {
    let holder = CredentialHolder::new();
    let plan = |generation, route| {
        serde_json::from_value::<CredentialPlan>(serde_json::json!({
            "value": "fixture-runtime-authority",
            "custody_generation": generation,
            "github_route": route,
            "github_public_only": true,
        }))
        .expect("the credential wire accepts negotiated public-read authority")
    };
    assert!(holder
        .install(&plan(None, serde_json::Value::Null))
        .await
        .is_err());
    assert!(holder
        .install(&plan(Some(1), serde_json::Value::Null))
        .await
        .is_ok());
    let serialized = serde_json::to_value(plan(Some(1), serde_json::Value::Null)).unwrap();
    assert_eq!(serialized["github_public_only"], true);
    let managed = CredentialPlan {
        github_public_only: false,
        value: RuntimeCredential::new("fixture-runtime-authority"),
        custody_generation: Some(1),
        github_route: None,
    };
    assert_eq!(
        holder.install(&managed).await.unwrap_err().code,
        "credential_generation_conflict"
    );
    install(&holder, 2).await;
    assert_eq!(
        holder
            .install(&plan(Some(1), serde_json::Value::Null))
            .await
            .unwrap_err()
            .code,
        "credential_generation_rollback"
    );
    let mut selected = public_plan(Some(3));
    selected.github_route = Some(layer3_adapter::GithubCredentialRoute {
        service_id: "example-authority".into(),
        catalog_id: "example-catalog".into(),
        other_services: Vec::new(),
        repository_scope: None,
    });
    assert_eq!(
        holder.install(&selected).await.unwrap_err().code,
        "credential_public_github_invalid",
    );
}

#[tokio::test]
async fn public_metadata_handles_failures_without_redirect_or_caller_headers() {
    use crate::upstream::{github_public_read, proxy_router_with_public};
    use tower::ServiceExt as _;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin: reqwest::Url = format!("http://{}", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let (sent, mut received) = mpsc::channel(8);
    let server = tokio::spawn(async move {
        let app = axum::Router::new().fallback(any(move |request: axum::extract::Request| {
            let sent = sent.clone();
            async move {
                let (parts, _) = request.into_parts();
                for header in [
                    "authorization",
                    "cookie",
                    "open-sandbox-api-key",
                    "x-fixture",
                ] {
                    assert!(!parts.headers.contains_key(header));
                }
                let path = parts.uri.path().to_owned();
                sent.send(path.clone()).await.unwrap();
                match path.as_str() {
                    "/repos/example/redirect" => (
                        StatusCode::FOUND,
                        [(header::LOCATION, "/repos/example/redirect-target")],
                    )
                        .into_response(),
                    "/repos/example/limited" => {
                        (StatusCode::FORBIDDEN, [("x-ratelimit-remaining", "0")]).into_response()
                    }
                    "/repos/example/hidden" => StatusCode::NOT_FOUND.into_response(),
                    "/repos/example/wrong-content" => (StatusCode::OK, "not JSON").into_response(),
                    "/repos/example/oversized" => (
                        [(header::CONTENT_TYPE, "application/json")],
                        " ".repeat(4 * 1024 * 1024 + 1),
                    )
                        .into_response(),
                    _ => axum::Json(serde_json::json!({
                        "private": false,
                        "permissions": {"push": true},
                    }))
                    .into_response(),
                }
            }
        }));
        axum::serve(listener, app).await.unwrap();
    });
    let holder = CredentialHolder::new();
    holder.install(&public_plan(Some(1))).await.unwrap();
    let proxy = proxy_router_with_public(
        TargetBase::parse("http://127.0.0.1:1").unwrap(),
        holder,
        Some("api.github.com"),
        false,
        false,
        Some(github_public_read::Client::fixture(origin)),
    );
    for (repo, expected) in [
        ("normal", StatusCode::OK),
        ("redirect", StatusCode::BAD_GATEWAY),
        ("limited", StatusCode::TOO_MANY_REQUESTS),
        ("hidden", StatusCode::NOT_FOUND),
        ("wrong-content", StatusCode::BAD_GATEWAY),
        ("oversized", StatusCode::BAD_GATEWAY),
    ] {
        let path = format!("/repos/example/{repo}");
        let request = axum::http::Request::builder()
            .uri(&path)
            .header(header::HOST, "api.github.com")
            .header(header::AUTHORIZATION, format!("token {PLACEHOLDER}"))
            .header(header::COOKIE, "fixture=mock")
            .header("open-sandbox-api-key", "synthetic")
            .header("x-fixture", "sentinel")
            .body(Body::empty())
            .unwrap();
        let response = proxy.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), expected);
        assert!(!response.headers().contains_key(header::LOCATION));
        assert_eq!(received.try_recv().unwrap(), path);
        assert!(received.try_recv().is_err());
        if expected == StatusCode::OK {
            let body = axum::body::to_bytes(response.into_body(), 128)
                .await
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body, serde_json::json!({"private": false}));
        }
    }
    server.abort();
    let _ = server.await;
}

#[tokio::test]
#[ignore = "requires pinned gh and public GitHub HTTPS egress"]
async fn genuine_cli_public_github_metadata_tracks_live_credential_rotation() {
    let executable = std::env::var("CMA_GH_CONTRACT_EXECUTABLE").expect("explicit gh executable");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fixture = Fixture::new(&format!("http://{}", listener.local_addr().unwrap()));
    let (managed, mut observed) = mpsc::channel(10);
    let server = tokio::spawn(async move {
        let app = axum::Router::new().fallback(any(move |request: axum::extract::Request| {
            let managed = managed.clone();
            async move {
                managed
                    .send((request.method().clone(), request.uri().path().to_owned()))
                    .await
                    .unwrap();
                (
                    StatusCode::FORBIDDEN,
                    axum::Json(serde_json::json!({
                        "message": "synthetic managed refusal"
                    })),
                )
            }
        }));
        axum::serve(listener, app).await.unwrap();
    });
    let holder = CredentialHolder::new();
    PreparedGithubProxy::bind(&fixture.config)
        .await
        .unwrap()
        .start(holder.clone());

    let cli = |args: Vec<&'static str>| {
        let mut child = tokio::process::Command::new(&executable);
        child
            .env_clear()
            .envs(&fixture.environment)
            .env("HOME", &fixture.root);
        child.args(args);
        child
    };
    for (generation, public) in [(1, true), (2, false), (3, true)] {
        if public {
            holder
                .install(&public_plan(Some(generation)))
                .await
                .unwrap();
        } else {
            install(&holder, generation).await;
        }
        for endpoint in ["repos/cli/cli", "repos/cli/cli/releases/latest"] {
            let output = cli(vec!["api", endpoint]).output().await.unwrap();
            assert_eq!(
                output.status.success(),
                public,
                "unexpected gh result for generation {generation}"
            );
            if public {
                let data: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
                if endpoint.ends_with("/latest") {
                    assert!(data["tag_name"].is_string());
                } else {
                    assert_eq!(data["full_name"], "cli/cli");
                    assert!(data.get("permissions").is_none());
                }
                assert!(observed.try_recv().is_err());
            } else {
                assert_eq!(
                    observed.try_recv().unwrap().1,
                    format!("/api/v1/proxy/s/api-github/{endpoint}")
                );
            }
        }
    }
    let release = cli(vec![
        "release", "view", "-R", "cli/cli", "--json", "tagName",
    ])
    .output()
    .await
    .unwrap();
    assert!(release.status.success());
    assert!(
        serde_json::from_slice::<serde_json::Value>(&release.stdout).unwrap()["tagName"]
            .is_string()
    );
    assert!(observed.try_recv().is_err());
    let output = cli(vec!["api", "--method", "POST", "repos/cli/cli/releases"])
        .output()
        .await
        .unwrap();
    assert!(!output.status.success());
    let (method, path) = observed.try_recv().unwrap();
    assert_eq!(method, axum::http::Method::POST);
    assert_eq!(path, "/api/v1/proxy/s/api-github/repos/cli/cli/releases");
    server.abort();
    let _ = server.await;
}
