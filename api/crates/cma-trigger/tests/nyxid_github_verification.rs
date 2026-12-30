use cma_trigger::nyxid::{
    github::{
        repository::{GitHubRepositoryEvidence, GitHubRepositoryRequest},
        verification::{
            GitHubOwnerRepositoryEvidence, GitHubOwnerRepositoryRequest, GitHubOwnerScope,
        },
    },
    NyxidTransport,
};
use layer2_core::trigger_domain::ServiceConnectionError;
use reqwest::{header::HeaderMap, Client};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::Instant;

use super::nyxid_github_cases::github_repository_fixture;

const DETAIL: &str = "/api/v1/keys/linked";
const SCOPE: &str = "/api/v1/proxy/catalog/user?_nyxid_via=linked";
const REPO: &str = "/api/v1/proxy/catalog/repos/octo/sample?_nyxid_via=linked";
const REFERENCE: &str = "/api/v1/proxy/catalog/repos/octo/sample/commits/main?_nyxid_via=linked";

type Reply = (&'static str, u16, &'static str, Value);

fn retry_delay(_: &HeaderMap) -> Duration {
    Duration::ZERO
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(4)
}

fn row(id: &str, slug: &str) -> Value {
    json!({"id":id, "slug":slug, "catalog_service_id":"catalog", "is_active":true})
}

fn feeds(rows: Vec<Value>) -> Vec<Reply> {
    vec![
        (
            "/api/v1/services",
            200,
            "",
            json!({"services":[{"id":"catalog","slug":"github"}]}),
        ),
        ("/api/v1/user-services", 200, "", json!({"services":rows})),
    ]
}

fn detail(scopes: &[&str]) -> Reply {
    (
        DETAIL,
        200,
        "",
        json!({"id":"linked", "slug":"github", "catalog_service_id":"catalog",
        "label":"Owner GitHub", "granted_scopes":scopes, "credential_type":"oauth2",
        "is_active":true, "status":"active", "connection_status":"active"}),
    )
}

fn repository_request<'a>(
    retained: Option<&'a str>,
    requested: Option<&'a str>,
) -> GitHubOwnerRepositoryRequest<'a> {
    GitHubOwnerRepositoryRequest {
        retained_connection: retained,
        requested_connection: requested,
        repository: GitHubRepositoryRequest {
            url: "https://github.com/octo/sample",
            reference: None,
            pinned_commit: None,
        },
    }
}

#[tokio::test]
async fn github_owner_scope_checks_compatibility_and_exact_binding_before_live_observation() {
    let client = Client::new();
    let (endpoint, serve) = github_repository_fixture(vec![]).await;
    let transport = NyxidTransport::new(&client, &endpoint, retry_delay);
    assert_eq!(
        transport
            .github_owner_scope("test-provider", "github", "bad/id", None, deadline())
            .await,
        Err(ServiceConnectionError::Refused)
    );
    serve.await.unwrap();

    let mut foreign = row("linked", "github");
    foreign["catalog_service_id"] = json!("foreign");
    let (endpoint, serve) = github_repository_fixture(feeds(vec![foreign])).await;
    let transport = NyxidTransport::new(&client, &endpoint, retry_delay);
    assert_eq!(
        transport
            .github_owner_scope("test-provider", "github", "linked", Some(false), deadline())
            .await,
        Err(ServiceConnectionError::Refused)
    );
    serve.await.unwrap();

    for scopes in [&["public_repo"][..], &["repo:status"][..]] {
        let mut replies = feeds(vec![row("linked", "github")]);
        replies.push(detail(scopes));
        let (endpoint, serve) = github_repository_fixture(replies).await;
        let transport = NyxidTransport::new(&client, &endpoint, retry_delay);
        assert_eq!(
            transport
                .github_owner_scope("test-provider", "github", "linked", None, deadline())
                .await,
            Err(ServiceConnectionError::Refused)
        );
        serve.await.unwrap();
    }

    for (public_write, recorded, observed) in [
        (None, "repo", "repo"),
        (Some(true), "public_repo", "public_repo"),
    ] {
        let mut replies = feeds(vec![row("linked", "github")]);
        replies.extend([detail(&[recorded]), (SCOPE, 200, observed, json!({}))]);
        let (endpoint, serve) = github_repository_fixture(replies).await;
        let transport = NyxidTransport::new(&client, &endpoint, retry_delay);
        assert_eq!(
            transport
                .github_owner_scope(
                    "test-provider",
                    "github",
                    "linked",
                    public_write,
                    deadline()
                )
                .await,
            Ok(GitHubOwnerScope {
                catalog_id: "catalog".into(),
                connection_id: "linked".into(),
                satisfied: true
            })
        );
        serve.await.unwrap();
    }
}

#[tokio::test]
async fn github_required_owner_scope_refuses_an_observed_but_insufficient_scope() {
    let client = Client::new();
    let mut replies = feeds(vec![row("linked", "github")]);
    replies.extend([
        detail(&["public_repo"]),
        (SCOPE, 200, "public_repo", json!({})),
    ]);
    let (endpoint, serve) = github_repository_fixture(replies).await;
    let transport = NyxidTransport::new(&client, &endpoint, retry_delay);
    assert_eq!(
        transport
            .require_github_owner_scope(
                "test-provider",
                "github",
                "linked",
                Some(false),
                deadline()
            )
            .await,
        Err(ServiceConnectionError::Refused)
    );
    serve.await.unwrap();
}

#[tokio::test]
async fn github_owner_repository_does_not_recover_from_an_invalid_retained_id() {
    let client = Client::new();
    let (endpoint, serve) = github_repository_fixture(feeds(vec![row("linked", "github")])).await;
    let transport = NyxidTransport::new(&client, &endpoint, retry_delay);
    assert_eq!(
        transport
            .github_owner_repository(
                "test-provider",
                "github",
                false,
                repository_request(Some("bad/id"), Some("linked")),
                deadline()
            )
            .await,
        Err(ServiceConnectionError::Malformed(
            "NyxID response was not usable".into()
        ))
    );
    serve.await.unwrap();

    let (endpoint, serve) = github_repository_fixture(feeds(vec![])).await;
    let transport = NyxidTransport::new(&client, &endpoint, retry_delay);
    assert_eq!(
        transport
            .github_owner_repository(
                "test-provider",
                "github",
                false,
                repository_request(None, None),
                deadline()
            )
            .await,
        Ok(GitHubOwnerRepositoryEvidence::MissingConnection)
    );
    serve.await.unwrap();

    let (endpoint, serve) =
        github_repository_fixture(feeds(vec![row("linked", "github"), row("other", "github")]))
            .await;
    let transport = NyxidTransport::new(&client, &endpoint, retry_delay);
    assert_eq!(
        transport
            .github_owner_repository(
                "test-provider",
                "github",
                false,
                repository_request(None, None),
                deadline()
            )
            .await,
        Err(ServiceConnectionError::Malformed(
            "NyxID response was not usable".into()
        ))
    );
    serve.await.unwrap();
}

#[tokio::test]
async fn github_owner_repository_reads_only_the_retained_authorized_binding() {
    let client = Client::new();
    let mut replies = feeds(vec![row("linked", "github"), row("requested", "alternate")]);
    replies.extend([
        detail(&["repo"]),
        (SCOPE, 200, "repo", json!({})),
        (
            REPO,
            200,
            "repo",
            json!({"full_name":"octo/sample", "default_branch":"main",
            "private":true, "disabled":false, "archived":false}),
        ),
        (REFERENCE, 200, "repo", json!({"sha":"A".repeat(40)})),
    ]);
    let (endpoint, serve) = github_repository_fixture(replies).await;
    let transport = NyxidTransport::new(&client, &endpoint, retry_delay);
    assert_eq!(
        transport
            .github_owner_repository(
                "test-provider",
                "github",
                false,
                repository_request(Some("linked"), Some("requested")),
                deadline()
            )
            .await,
        Ok(GitHubOwnerRepositoryEvidence::Observed {
            connection_id: "linked".into(),
            evidence: GitHubRepositoryEvidence::Verified {
                commit: "a".repeat(40),
                repository: "octo/sample".into()
            }
        })
    );
    serve.await.unwrap();
}
