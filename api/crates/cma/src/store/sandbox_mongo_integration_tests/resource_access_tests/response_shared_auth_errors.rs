use super::*;
use layer2_core::account_deletion::{AccountDeletionError, AccountStanding};
use reqwest::StatusCode;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
struct Standing(AtomicBool);

#[async_trait::async_trait]
impl AccountStanding for Standing {
    async fn erasing(&self, _: &layer2_core::SubjectId) -> Result<bool, AccountDeletionError> {
        if self.0.load(Ordering::SeqCst) {
            return Err(AccountDeletionError::Unavailable);
        }
        Ok(false)
    }
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn shared_responses_observation_404_matches_the_public_contract() {
    let (f, id) = retained(100).await;
    let mut expected = None;
    let client = client();
    for enabled in [false, true] {
        let replicas = servers_mode(&f, enabled).await;
        let server = &replicas[0];
        for suffix in ["", "/events", "/output"] {
            let missing = format!("/api/v2/responses/resp_missing{suffix}");
            let existing = format!("/api/v2/responses/{id}{suffix}");
            let missing = request(&client, &f, server, &missing);
            let foreign = client
                .get(format!("{}{existing}", server.address))
                .bearer_auth("observer:unrelated-subject");
            for request in [missing, foreign] {
                let response = request.send().await.unwrap();
                assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);
                assert_eq!(response.headers()["content-type"], "application/json");
                assert_eq!(response.headers()["cache-control"], "private, no-store");
                let body: Value = response.json().await.unwrap();
                assert_eq!(body["error"]["code"], "response_not_found");
                assert_eq!(body, *expected.get_or_insert_with(|| body.clone()));
            }
        }
    }
    f.close().await;
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn shared_responses_concealment_during_standing_outage_matches_the_local_router() {
    let (mut f, id) = retained(100).await;
    let standing = Arc::new(Standing::default());
    f.response_read_standing = standing.clone();
    let client = client();
    for enabled in [false, true] {
        let replicas = servers_mode(&f, enabled).await;
        let server = &replicas[0];
        standing.0.store(true, Ordering::SeqCst);
        for (suffix, status) in [
            ("", StatusCode::SERVICE_UNAVAILABLE),
            ("/events", StatusCode::SERVICE_UNAVAILABLE),
            ("/output", StatusCode::SERVICE_UNAVAILABLE),
            (
                "/events?starting_after=invalid",
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            (
                "/output?after=legacy:0&after=legacy:1",
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
        ] {
            let missing = format!("/api/v2/responses/resp_missing{suffix}");
            let existing = format!("/api/v2/responses/{id}{suffix}");
            let foreign = |path: &str| {
                client
                    .get(format!("{}{path}", server.address))
                    .bearer_auth("observer:unrelated-subject")
            };
            let mut expected = None;
            for req in [
                foreign(&missing),
                foreign(&existing),
                request(&client, &f, server, &existing),
            ] {
                let response = req.send().await.unwrap();
                assert_eq!(
                    response.status(),
                    status,
                    "shared={enabled}, suffix={suffix}"
                );
                let headers = response.headers();
                assert_eq!(headers["content-type"], "application/json");
                if status == StatusCode::SERVICE_UNAVAILABLE {
                    assert_eq!(headers["retry-after"], "1");
                    assert_eq!(headers["cache-control"], "private, no-store");
                }
                let bytes = response.bytes().await.unwrap();
                assert_eq!(&bytes, expected.get_or_insert_with(|| bytes.clone()));
            }
        }
        standing.0.store(false, Ordering::SeqCst);
    }
    f.close().await;
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn shared_responses_preserve_the_public_authentication_error() {
    let (f, id) = retained(100).await;
    let client = client();
    let snapshot = format!("/api/v2/responses/{id}");
    let paths = [
        (reqwest::Method::GET, snapshot.clone()),
        (reqwest::Method::GET, format!("{snapshot}/events")),
        (reqwest::Method::GET, format!("{snapshot}/output")),
        (reqwest::Method::POST, "/api/v2/responses".into()),
        (
            reqwest::Method::POST,
            format!("/api/v2/agents/{}/responses", f.agent.id),
        ),
    ];
    for enabled in [false, true] {
        let replicas = servers_mode(&f, enabled).await;
        let server = &replicas[0];
        for (method, path) in &paths {
            let mut request = client.request(method.clone(), format!("{}{path}", server.address));
            if method == reqwest::Method::POST {
                request = request.json(&serde_json::json!({}));
            }
            let response = request.send().await.unwrap();
            assert_eq!(
                response.status(),
                reqwest::StatusCode::UNAUTHORIZED,
                "{enabled}: {path}"
            );
            assert_eq!(response.headers()["content-type"], "application/json");
            let json: Value = response.json().await.unwrap();
            assert_eq!(json["error"]["code"], "authentication_required");
            assert_eq!(json["error"]["type"], "invalid_request_error");
            assert!(json["error"]["message"]
                .as_str()
                .is_some_and(|value| !value.is_empty()));
            assert!(json["error"].get("param").is_some_and(Value::is_null));
        }
        let authorized = request(&client, &f, server, &snapshot)
            .send()
            .await
            .unwrap();
        assert_eq!(authorized.status(), reqwest::StatusCode::OK);
    }
    f.client.database(&f.name).drop().await.unwrap();
}
