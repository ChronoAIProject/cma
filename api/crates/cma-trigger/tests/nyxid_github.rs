use cma_trigger::nyxid::{
    github::{observed_oauth_scopes, repository_path, valid_browser_id, valid_git_scope},
    NyxidTransport,
};
use layer2_core::trigger_domain::ServiceConnectionError;
use reqwest::header::{HeaderMap, HeaderValue};
use serde_json::json;
use std::time::Duration;
use tokio::time::Instant;

#[test]
fn github_provider_tokens_pin_path_and_scope_grammar() {
    assert!(valid_browser_id(&"a".repeat(128)));
    assert!(!valid_browser_id(&"a".repeat(129)));
    assert!(valid_browser_id("A-b_3"));
    assert!(!valid_browser_id("key:owner"));
    assert!(!valid_browser_id("key%2Fowner"));
    assert!(valid_git_scope("repo:status"));
    assert!(!valid_git_scope(" repo"));
    assert!(!valid_git_scope("répo"));
    assert_eq!(
        repository_path("https://github.com/Owner-1/repo.name.git//"),
        Some(["Owner-1", "repo.name"])
    );
    for invalid in [
        "http://github.com/owner/repo",
        "https://github.com/owner/../",
        "https://github.com/owner/repo/extra",
        "https://github.com/owner/repo?x=1",
        "https://github.com/owner/.git",
    ] {
        assert_eq!(repository_path(invalid), None, "{invalid}");
    }
}

#[test]
fn github_scope_header_preserves_typed_refusals() {
    let mut headers = HeaderMap::new();
    for values in [vec![], vec!["repo", "public_repo"]] {
        headers.clear();
        for value in values {
            headers.append("x-oauth-scopes", HeaderValue::from_static(value));
        }
        assert_eq!(
            observed_oauth_scopes(&headers).unwrap_err(),
            ServiceConnectionError::Unavailable(
                "selected GitHub credential scope was not observed".into()
            )
        );
    }
    headers.insert("x-oauth-scopes", HeaderValue::from_static("  "));
    assert!(observed_oauth_scopes(&headers).unwrap().is_empty());
    headers.insert(
        "x-oauth-scopes",
        HeaderValue::from_static("repo, repo:status"),
    );
    assert_eq!(
        observed_oauth_scopes(&headers).unwrap(),
        vec!["repo", "repo:status"]
    );
    for malformed in [
        "repo, ".to_owned(),
        "r/e".to_owned(),
        ["repo"; 101].join(","),
    ] {
        headers.insert("x-oauth-scopes", HeaderValue::from_str(&malformed).unwrap());
        assert_eq!(
            observed_oauth_scopes(&headers).unwrap_err(),
            ServiceConnectionError::Malformed("NyxID response was not usable".into())
        );
    }
    headers.insert(
        "x-oauth-scopes",
        HeaderValue::from_str(&["repo"; 100].join(",")).unwrap(),
    );
    assert_eq!(observed_oauth_scopes(&headers).unwrap().len(), 100);
}

#[tokio::test]
async fn github_account_read_keeps_optional_live_observation() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn no_retry(_: &HeaderMap) -> Duration {
        panic!("a GitHub account read must not consult a retry hint")
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let serve = tokio::spawn(async move {
        for (id, login, scopes) in [
            (17, "Owner-1", "x-oauth-scopes: repo, repo:status\r\n"),
            (18, "Owner_2", ""),
            (0, "Owner-1", "x-oauth-scopes: repo\r\n"),
            (17, "Owner/1", ""),
        ] {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            let mut buf = [0u8; 1024];
            while !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                let size = socket.read(&mut buf).await.unwrap();
                assert!(size > 0);
                bytes.extend_from_slice(&buf[..size]);
            }
            let request = std::str::from_utf8(&bytes).unwrap();
            assert_eq!(
                request.lines().next(),
                Some("GET /api/v1/proxy/catalog/user?_nyxid_via=linked HTTP/1.1")
            );
            assert!(request
                .lines()
                .any(|line| line.eq_ignore_ascii_case("authorization: Bearer test-provider")));
            let body = json!({"id": id, "login": login}).to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\n{scopes}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        }
    });
    let client = reqwest::Client::new();
    let transport = NyxidTransport::new(&client, &endpoint, no_retry);
    let read = || {
        transport.github_account(
            "test-provider",
            "catalog",
            "linked",
            Instant::now() + Duration::from_secs(4),
        )
    };
    let account = read().await.unwrap();
    assert_eq!(account.id, 17);
    assert_eq!(
        serde_json::to_value(account).unwrap(),
        json!({"login": "Owner-1", "observed_scopes": ["repo", "repo:status"]})
    );
    let unobserved = read().await.unwrap();
    assert_eq!(unobserved.login, "Owner_2");
    assert_eq!(unobserved.observed_scopes, None);
    assert!(read().await.is_none());
    assert!(read().await.is_none());
    serve.await.unwrap();
}

#[test]
fn github_scope_uses_exact_requirements() {
    use cma_trigger::nyxid::github::rules::{github_accepted_scopes, github_scope_intersection};
    let public = github_accepted_scopes(true);
    let private = github_accepted_scopes(false);
    assert_eq!(public, &["public_repo", "repo"]);
    assert_eq!(private, &["repo"]);
    assert!(github_scope_intersection(public, &["public_repo"]));
    assert!(github_scope_intersection(private, &["repo"]));
    assert!(!github_scope_intersection(private, &["public_repo"]));
    assert!(!github_scope_intersection(public, &["repo:status"]));
    assert!(!github_scope_intersection(public, &[]));
}

#[test]
fn github_inventory_binding_refuses_foreign_and_duplicate_rows() {
    use cma_trigger::nyxid::github::inventory::{
        github_default_binding, github_exact_binding, GitHubDefaultBinding::*,
    };
    use cma_trigger::nyxid::protocol::UserServiceRow;

    let rows: Vec<UserServiceRow> = serde_json::from_value(json!([
        {"id":"owner-key","slug":"github","catalog_service_id":"catalog","is_active":true},
        {"id":"other-key","slug":"custom","catalog_service_id":"other","is_active":true},
        {"id":"owner-key","slug":"second","catalog_service_id":"catalog","is_active":true},
        {"id":"denied","slug":"github","catalog_service_id":"catalog","is_active":true,
         "credential_source":{"type":"org","allowed":false}},
        {"id":"idle","slug":"github","catalog_service_id":"catalog","is_active":false}
    ]))
    .unwrap();
    assert!(matches!(
        github_default_binding("github", "catalog", &rows[..1]),
        Exact("owner-key")
    ));
    assert!(matches!(
        github_default_binding("github", "catalog", &rows[3..4]),
        Unverified
    ));
    assert!(matches!(
        github_default_binding("github", "catalog", &rows[4..]),
        Missing
    ));
    assert!(matches!(
        github_default_binding("github", "catalog", &rows[1..2]),
        Missing
    ));
    assert!(matches!(
        github_default_binding("github", "catalog", &rows),
        Unverified
    ));
    assert_eq!(
        github_exact_binding("owner-key", "catalog", &rows[..1])
            .unwrap()
            .id,
        "owner-key"
    );
    for (id, catalog, candidates) in [
        ("owner-key", "catalog", &rows[..]),
        ("other-key", "catalog", &rows[..]),
        ("owner-key", "other", &rows[..1]),
        ("denied", "catalog", &rows[..]),
        ("github", "catalog", &rows[..1]),
    ] {
        assert!(matches!(
            github_exact_binding(id, catalog, candidates),
            Err(ServiceConnectionError::Refused)
        ));
    }
}

#[tokio::test]
async fn github_detail_read_checks_bound_identity_and_status() {
    use cma_trigger::nyxid::github::inventory_rules::GitHubEvidenceState;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn no_retry(_: &HeaderMap) -> Duration {
        Duration::ZERO
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let serve = tokio::spawn(async move {
        for (catalog, active, status, scope_count) in [
            ("catalog", true, "active", 100),
            ("catalog", true, "disconnected", 1),
            ("catalog", false, "active", 1),
            ("foreign", true, "active", 1),
            ("catalog", true, "active", 101),
        ] {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let size = socket.read(&mut buf).await.unwrap();
                assert!(size > 0);
                request.extend_from_slice(&buf[..size]);
            }
            let request = std::str::from_utf8(&request).unwrap();
            assert_eq!(
                request.lines().next(),
                Some("GET /api/v1/keys/provider-key HTTP/1.1")
            );
            assert!(request
                .lines()
                .any(|line| line.eq_ignore_ascii_case("authorization: Bearer test-provider")));
            let body = json!({
                "id":"provider-key", "slug":"custom", "catalog_service_id":catalog,
                "label":"Provider key", "granted_scopes":vec!["repo"; scope_count],
                "is_active":active, "credential_type":"oauth2", "status":"active",
                "connection_status":status,
            })
            .to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        }
    });
    let http = reqwest::Client::new();
    let transport = NyxidTransport::new(&http, &endpoint, no_retry);
    for state in [
        GitHubEvidenceState::Active,
        GitHubEvidenceState::Unknown,
        GitHubEvidenceState::Inactive,
    ] {
        let evidence = transport
            .github_detail(
                "test-provider",
                "provider-key",
                "custom",
                "catalog",
                Instant::now() + Duration::from_secs(4),
            )
            .await
            .unwrap();
        assert_eq!(evidence.state, state);
        assert_eq!(evidence.id, "provider-key");
        assert_eq!(evidence.label, "Provider key");
    }
    for _ in 0..2 {
        assert!(matches!(
            transport
                .github_detail(
                    "test-provider",
                    "provider-key",
                    "custom",
                    "catalog",
                    Instant::now() + Duration::from_secs(4)
                )
                .await,
            Err(ServiceConnectionError::Malformed(_))
        ));
    }
    serve.await.unwrap();
}

#[tokio::test]
async fn github_source_requires_a_single_catalog_slug() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn no_retry(_: &HeaderMap) -> Duration {
        Duration::ZERO
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let serve = tokio::spawn(async move {
        for duplicate in [false, true] {
            let mut catalog_seen = false;
            let mut rows_seen = false;
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    let size = socket.read(&mut buf).await.unwrap();
                    assert!(size > 0);
                    request.extend_from_slice(&buf[..size]);
                }
                let request = std::str::from_utf8(&request).unwrap();
                assert!(request
                    .lines()
                    .any(|line| line.eq_ignore_ascii_case("authorization: Bearer test-provider")));
                let body = match request.lines().next().unwrap() {
                    "GET /api/v1/services HTTP/1.1" => {
                        assert!(!catalog_seen);
                        catalog_seen = true;
                        if duplicate {
                            json!({"services":[{"id":"catalog","slug":"github"},{"id":"second","slug":"github"}]})
                        } else {
                            json!({"services":[{"id":"catalog","slug":"github"},{"id":"other","slug":"other"}]})
                        }
                    }
                    "GET /api/v1/user-services HTTP/1.1" => {
                        assert!(!rows_seen);
                        rows_seen = true;
                        json!({"services":[{"id":"owner-key","slug":"custom","catalog_service_id":"catalog","is_active":true}]})
                    }
                    other => panic!("unexpected provider request {other}"),
                }.to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
            assert!(catalog_seen && rows_seen);
        }
    });
    let http = reqwest::Client::new();
    let transport = NyxidTransport::new(&http, &endpoint, no_retry);
    let (catalog, rows) = transport
        .github_source(
            "test-provider",
            "github",
            Instant::now() + Duration::from_secs(4),
        )
        .await
        .unwrap();
    assert_eq!(catalog, "catalog");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "owner-key");
    assert!(matches!(
        transport
            .github_source(
                "test-provider",
                "github",
                Instant::now() + Duration::from_secs(4)
            )
            .await,
        Err(ServiceConnectionError::Malformed(_))
    ));
    serve.await.unwrap();
}

pub(super) async fn github_repository_fixture(
    replies: Vec<(&'static str, u16, &'static str, serde_json::Value)>,
) -> (String, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let serve = tokio::spawn(async move {
        let mut replies = replies.into_iter();
        let mut reordered_feed = None;
        while let Some((expected_path, status, scopes, body)) =
            reordered_feed.take().or_else(|| replies.next())
        {
            let (mut socket, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
                .await
                .unwrap()
                .unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let size = socket.read(&mut buf).await.unwrap();
                assert!(size > 0);
                request.extend_from_slice(&buf[..size]);
            }
            let request = std::str::from_utf8(&request).unwrap();
            let actual = request
                .lines()
                .next()
                .unwrap()
                .strip_prefix("GET ")
                .unwrap()
                .strip_suffix(" HTTP/1.1")
                .unwrap();
            // The catalog and owner list are issued together. Every later
            // provider request remains ordered by the supplied fixture.
            let (status, scopes, body) =
                if actual == "/api/v1/user-services" && expected_path == "/api/v1/services" {
                    let (path, list_status, list_scopes, list_body) = replies.next().unwrap();
                    assert_eq!(path, actual);
                    reordered_feed = Some((expected_path, status, scopes, body));
                    (list_status, list_scopes, list_body)
                } else {
                    assert_eq!(actual, expected_path);
                    (status, scopes, body)
                };
            assert!(request
                .lines()
                .any(|line| line.eq_ignore_ascii_case("authorization: Bearer test-provider")));
            if expected_path.contains("/repos/") {
                assert!(request
                    .lines()
                    .any(|line| line.eq_ignore_ascii_case("Accept: application/vnd.github+json")));
                assert!(request
                    .lines()
                    .any(|line| line.eq_ignore_ascii_case("X-GitHub-Api-Version: 2022-11-28")));
            }
            let body = body.to_string();
            let response = format!("HTTP/1.1 {status} provider\r\nx-oauth-scopes: {scopes}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            socket.write_all(response.as_bytes()).await.unwrap();
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(200), listener.accept())
                .await
                .is_err(),
            "unexpected additional provider effect after the refusal"
        );
    });
    (endpoint, serve)
}

#[tokio::test]
async fn github_live_scope_refuses_mismatch_before_repository_reads() {
    use cma_trigger::nyxid::github::repository::{GitHubRepositoryRequest, GitHubScopeObservation};
    fn no_retry(_: &HeaderMap) -> Duration {
        Duration::ZERO
    }

    let (endpoint, serve) = github_repository_fixture(vec![(
        "/api/v1/proxy/catalog/user?_nyxid_via=linked",
        200,
        "public_repo",
        json!({}),
    )])
    .await;
    let client = reqwest::Client::new();
    let transport = NyxidTransport::new(&client, &endpoint, no_retry);
    let recorded = ["repo".to_owned()];
    let result = transport
        .github_repository_evidence(
            "test-provider",
            "catalog",
            GitHubScopeObservation {
                connection_id: "linked",
                active_oauth: true,
                scopes: Some(&recorded),
            },
            false,
            GitHubRepositoryRequest {
                url: "https://github.com/owner/repo",
                reference: None,
                pinned_commit: None,
            },
            Instant::now() + Duration::from_secs(4),
        )
        .await;
    assert_eq!(
        result,
        Err(ServiceConnectionError::Malformed(
            "NyxID response was not usable".into()
        ))
    );
    serve.await.unwrap();
}

#[tokio::test]
async fn github_repository_read_checks_metadata_before_reference() {
    use cma_trigger::nyxid::github::repository::{
        GitHubRepositoryEvidence, GitHubRepositoryRequest, GitHubScopeObservation,
    };
    fn no_retry(_: &HeaderMap) -> Duration {
        Duration::ZERO
    }

    let metadata = json!({
        "full_name":"Owner/Repo","default_branch":"main",
        "private":false,"disabled":false,"archived":false,"permissions":{"push":true}
    });
    let mut private = metadata.clone();
    private["private"] = json!(true);
    let user = "/api/v1/proxy/catalog/user?_nyxid_via=linked";
    let repo = "/api/v1/proxy/catalog/repos/owner/repo?_nyxid_via=linked";
    let commit = "/api/v1/proxy/catalog/repos/owner/repo/commits/feature%2Ftest?_nyxid_via=linked";
    let pinned_path = "/api/v1/proxy/catalog/repos/owner/repo/commits/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA?_nyxid_via=linked";
    let (endpoint, serve) = github_repository_fixture(vec![
        (user, 200, "repo", json!({})),
        (repo, 200, "repo", private),
        (user, 200, "repo", json!({})),
        (repo, 200, "repo", metadata.clone()),
        (commit, 200, "repo", json!({"sha":"A".repeat(40)})),
        (user, 200, "repo", json!({})),
        (repo, 200, "repo", metadata.clone()),
        (commit, 404, "repo", json!({})),
        (user, 200, "repo", json!({})),
        (repo, 200, "repo", metadata),
        (pinned_path, 200, "repo", json!({"sha":"b".repeat(40)})),
    ])
    .await;
    let client = reqwest::Client::new();
    let transport = NyxidTransport::new(&client, &endpoint, no_retry);
    let recorded = ["repo".to_owned()];
    for expected in [
        GitHubRepositoryEvidence::RepositoryUnavailable,
        GitHubRepositoryEvidence::Verified {
            commit: "a".repeat(40),
            repository: "owner/repo".into(),
        },
        GitHubRepositoryEvidence::ReferenceUnavailable,
    ] {
        let actual = transport
            .github_repository_evidence(
                "test-provider",
                "catalog",
                GitHubScopeObservation {
                    connection_id: "linked",
                    active_oauth: true,
                    scopes: Some(&recorded),
                },
                true,
                GitHubRepositoryRequest {
                    url: "https://github.com/owner/repo",
                    reference: Some("feature/test"),
                    pinned_commit: None,
                },
                Instant::now() + Duration::from_secs(4),
            )
            .await
            .unwrap();
        assert_eq!(actual, expected);
    }
    let mismatched = transport
        .github_repository_evidence(
            "test-provider",
            "catalog",
            GitHubScopeObservation {
                connection_id: "linked",
                active_oauth: true,
                scopes: Some(&recorded),
            },
            true,
            GitHubRepositoryRequest {
                url: "https://github.com/owner/repo",
                reference: Some("feature/test"),
                pinned_commit: Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
            },
            Instant::now() + Duration::from_secs(4),
        )
        .await;
    assert_eq!(
        mismatched,
        Err(ServiceConnectionError::Malformed(
            "NyxID response was not usable".into()
        ))
    );
    serve.await.unwrap();
}

#[test]
fn github_repository_reference_and_commit_keep_exact_bounds() {
    use cma_trigger::nyxid::github::repository_rules::{
        github_commit_evidence_valid, github_reference, github_repository_usable,
    };

    let selected = "é".repeat(127) + "a";
    let over = selected.clone() + "a";
    assert_eq!(
        github_reference(Some(&selected), Some("named"), "main"),
        Some(selected.as_str())
    );
    assert_eq!(github_reference(Some(&over), Some("named"), "main"), None);
    assert_eq!(github_reference(Some(""), Some("named"), "main"), None);
    assert_eq!(github_reference(None, Some("named"), "main"), Some("named"));
    assert_eq!(github_reference(None, None, "main"), Some("main"));
    assert!(github_commit_evidence_valid(&[b'A'; 40], None));
    assert!(github_commit_evidence_valid(&[b'f'; 64], None));
    assert!(!github_commit_evidence_valid(&[b'f'; 63], None));
    assert!(!github_commit_evidence_valid(&[b'g'; 40], None));
    assert!(!github_commit_evidence_valid(
        &[b'f'; 64],
        Some(&[b'e'; 64])
    ));
    assert!(github_commit_evidence_valid(&[b'A'; 40], Some(&[b'a'; 40])));
    assert!(!github_commit_evidence_valid(
        &[b'A'; 40],
        Some(&[b'a'; 39])
    ));
    assert!(!github_repository_usable(
        true, true, false, true, false, true
    ));
    assert!(!github_repository_usable(
        false, true, true, false, false, true
    ));
}

#[tokio::test]
async fn github_inventory_requires_owner_credential_and_open_deadline_before_any_read() {
    use cma_trigger::nyxid::github::choices::GitHubInventoryError;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let http = reqwest::Client::new();
    let transport = NyxidTransport::new(&http, &url, |_| Duration::ZERO);
    let now = Instant::now();

    for (credential, deadline) in [
        (None, now + Duration::from_secs(1)),
        (Some("test-provider"), now),
    ] {
        let result = transport
            .github_inventory_until(credential, "github", deadline, true)
            .await;
        assert!(matches!(result, Err(GitHubInventoryError::Unavailable)));
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(25), listener.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn github_inventory_checks_choices_before_any_detail_read() {
    use cma_trigger::nyxid::github::choices::GitHubInventoryError;

    fn no_retry(_: &HeaderMap) -> Duration {
        Duration::ZERO
    }

    let mut over_limit = vec![
        json!({"id":"same", "slug":"other","catalog_service_id":"catalog","is_active":true});
        13
    ];
    over_limit[0]["id"] = json!("bad/id");
    let duplicate = vec![
        json!({"id":"same","slug":"github","catalog_service_id":"catalog","is_active":true}),
        json!({"id":"same","slug":"elsewhere","catalog_service_id":"other","is_active":true}),
    ];
    for (rows, expected) in [
        (over_limit, GitHubInventoryError::LimitExceeded),
        (duplicate, GitHubInventoryError::Unavailable),
    ] {
        let (url, serve) = github_inventory_fixture(rows, vec![]).await;
        let http = reqwest::Client::new();
        let transport = NyxidTransport::new(&http, &url, no_retry);
        let result = transport
            .github_inventory_until(
                Some("test-provider"),
                "github",
                Instant::now() + Duration::from_secs(4),
                true,
            )
            .await;
        assert!(matches!(result, Err(error) if error == expected));
        serve.await.unwrap();
    }
}

#[tokio::test]
async fn github_inventory_reads_accounts_only_for_active_choices() {
    use cma_trigger::nyxid::github::{
        choices::GitHubInventoryBinding, choices_rules::GitHubChoiceSource,
        inventory_rules::GitHubEvidenceState,
    };

    fn no_retry(_: &HeaderMap) -> Duration {
        Duration::ZERO
    }

    let rows = vec![
        json!({"id":"z-active","slug":"github","catalog_service_id":"catalog","is_active":true,
            "credential_source":{"type":"personal"}}),
        json!({"id":"a-inactive","slug":"custom","catalog_service_id":"catalog","is_active":false,
            "credential_source":{"type":"org","allowed":true}}),
        json!({"id":"denied","slug":"custom","catalog_service_id":"catalog","is_active":true,
            "credential_source":{"type":"org","allowed":false}}),
    ];
    let detail = |id, slug| {
        json!({
            "id":id, "slug":slug, "catalog_service_id":"catalog", "label":"Provider",
            "granted_scopes":["repo"],"is_active":true,"credential_type":"oauth2",
            "status":"active","connection_status":"active",
        })
    };
    let (url, serve) = github_inventory_fixture(
        rows,
        vec![
            ("/api/v1/keys/z-active", detail("z-active", "github")),
            ("/api/v1/keys/a-inactive", detail("a-inactive", "custom")),
            (
                "/api/v1/proxy/catalog/user?_nyxid_via=z-active",
                json!({"id":17,"login":"owner"}),
            ),
        ],
    )
    .await;
    let client = reqwest::Client::new();
    let transport = NyxidTransport::new(&client, &url, no_retry);
    let inventory = transport
        .github_inventory(
            "test-provider",
            "github",
            Instant::now() + Duration::from_secs(4),
            true,
        )
        .await
        .unwrap();
    assert_eq!(
        inventory.binding,
        GitHubInventoryBinding::Exact("z-active".into())
    );
    let [inactive, active] = inventory.connections.as_slice() else {
        panic!("expected two ordered choices")
    };
    assert_eq!(inactive.detail.id, "a-inactive");
    assert_eq!(inactive.detail.state, GitHubEvidenceState::Inactive);
    assert_eq!(inactive.source, GitHubChoiceSource::Organization);
    assert!(inactive.account.is_none());
    assert_eq!(active.detail.id, "z-active");
    assert_eq!(active.detail.state, GitHubEvidenceState::Active);
    assert_eq!(active.source, GitHubChoiceSource::Personal);
    assert_eq!(active.account.as_ref().unwrap().login, "owner");
    serve.await.unwrap();
}

async fn github_inventory_fixture(
    rows: Vec<serde_json::Value>,
    detail_replies: Vec<(&'static str, serde_json::Value)>,
) -> (String, tokio::task::JoinHandle<()>) {
    use std::collections::BTreeMap;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let serve = tokio::spawn(async move {
        let mut replies = BTreeMap::from([
            (
                "/api/v1/services",
                json!({"services":[{"id":"catalog","slug":"github"}]}),
            ),
            ("/api/v1/user-services", json!({"services":rows})),
        ]);
        replies.extend(detail_replies);
        while !replies.is_empty() {
            let (mut socket, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
                .await
                .unwrap()
                .unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let size = socket.read(&mut buffer).await.unwrap();
                assert!(size > 0);
                request.extend_from_slice(&buffer[..size]);
            }
            let request = std::str::from_utf8(&request).unwrap();
            assert!(request
                .lines()
                .any(|line| line.eq_ignore_ascii_case("authorization: Bearer test-provider")));
            let path = request
                .lines()
                .next()
                .unwrap()
                .strip_prefix("GET ")
                .unwrap()
                .strip_suffix(" HTTP/1.1")
                .unwrap();
            let body = replies
                .remove(path)
                .unwrap_or_else(|| panic!("unexpected provider effect {path}"))
                .to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(200), listener.accept())
                .await
                .is_err()
        );
    });
    (endpoint, serve)
}
