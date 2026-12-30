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
