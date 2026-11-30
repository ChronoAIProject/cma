use super::*;

#[tokio::test]
#[ignore = "requires the pinned genuine gh executable"]
async fn genuine_cli_status_rest_and_graphql_share_the_current_grant() {
    let executable = std::env::var("CMA_GH_CONTRACT_EXECUTABLE").expect("explicit gh executable");
    let version = tokio::process::Command::new(&executable)
        .arg("--version")
        .output()
        .await
        .unwrap();
    let pinned = include_str!("../../../../api/crates/layer4-runtime/Dockerfile")
        .lines()
        .find_map(|line| line.strip_prefix("ARG GH_VERSION="))
        .expect("runtime GitHub CLI pin");
    assert!(String::from_utf8(version.stdout)
        .unwrap()
        .starts_with(&format!("gh version {pinned} ")));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fixture = Fixture::new(&format!("http://{}", listener.local_addr().unwrap()));
    let (sent, mut received) = mpsc::channel(6);
    let upstream = tokio::spawn(async move {
        let app = axum::Router::new().fallback(any(move |request: axum::extract::Request| {
            let sent = sent.clone();
            async move {
                let credential = request.headers()[header::AUTHORIZATION].clone();
                let granted = credential == "Bearer scoped-fixture-generation-2";
                sent.send((request.uri().path().to_string(), credential))
                    .await
                    .unwrap();
                if granted {
                    (
                        StatusCode::OK,
                        [("x-oauth-scopes", "public_repo, read:user")],
                        axum::Json(serde_json::json!({
                            "login":"viewer", "data":{"viewer":{"login":"viewer"}}
                        })),
                    )
                        .into_response()
                } else {
                    (
                        StatusCode::FORBIDDEN,
                        axum::Json(serde_json::json!({
                            "message":"service not granted"
                        })),
                    )
                        .into_response()
                }
            }
        }));
        axum::serve(listener, app).await.unwrap();
    });
    let holder = CredentialHolder::new();
    PreparedGithubProxy::bind(&fixture.config)
        .await
        .unwrap()
        .start(holder.clone());
    for generation in [1, 2, 3] {
        install(&holder, generation).await;
        for (path, args) in [
            ("user", vec!["api", "user", "--jq", ".login"]),
            (
                "graphql",
                vec![
                    "api",
                    "graphql",
                    "-f",
                    "query=query { viewer { login } }",
                    "--jq",
                    ".data.viewer.login",
                ],
            ),
        ] {
            let output = tokio::process::Command::new(&executable)
                .env_clear()
                .envs(&fixture.environment)
                .env("HOME", &fixture.root)
                .args(args)
                .output()
                .await
                .unwrap();
            assert_eq!(
                output.status.success(),
                generation == 2,
                "unexpected gh status: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            if generation == 2 {
                assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "viewer");
            } else {
                assert!(String::from_utf8(output.stderr)
                    .unwrap()
                    .contains("HTTP 403"));
            }
            let (observed_path, credential) = received.recv().await.unwrap();
            assert_eq!(observed_path, format!("/api/v1/proxy/s/api-github/{path}"));
            assert_eq!(
                credential,
                format!("Bearer scoped-fixture-generation-{generation}")
            );
        }
        let status = tokio::process::Command::new(&executable)
            .env_clear()
            .envs(&fixture.environment)
            .env("HOME", &fixture.root)
            .args(["auth", "status", "--hostname", "github.com"])
            .output()
            .await
            .unwrap();
        assert_eq!(
            status.status.success(),
            generation == 2,
            "unexpected gh auth status: {}",
            String::from_utf8_lossy(&status.stderr)
        );
        let expected_paths = if generation == 2 {
            assert!(String::from_utf8_lossy(&status.stdout).contains("account viewer"));
            &["graphql", ""][..]
        } else {
            &["graphql"][..]
        };
        for path in expected_paths {
            let (observed_path, credential) = received.try_recv().unwrap();
            assert_eq!(observed_path, format!("/api/v1/proxy/s/api-github/{path}"));
            assert_eq!(
                credential,
                format!("Bearer scoped-fixture-generation-{generation}")
            );
        }
        assert!(received.try_recv().is_err());
    }
    let output = tokio::process::Command::new(&executable)
        .env_clear()
        .envs(&fixture.environment)
        .env("HOME", &fixture.root)
        .args(["api", "https://untrusted.example/user"])
        .output()
        .await
        .unwrap();
    assert!(!output.status.success());
    assert!(received.try_recv().is_err());
    upstream.abort();
    let _ = upstream.await;
}
