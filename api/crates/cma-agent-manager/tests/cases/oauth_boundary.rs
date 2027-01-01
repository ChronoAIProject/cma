use cma_agent_manager::producer_token::{
    oauth::ClientCredentialsProvider, ProducerScope, ProducerToken, ProducerTokenError,
    ProducerTokenProvider, StaticTokenProvider,
};
use serde_json::json;
use std::time::Duration;

#[path = "../../src/producer_token/oauth/test_support.rs"]
mod fixture;

#[tokio::test]
async fn exact_scope_and_token_response_edges() {
    let valid = json!({
        "access_token": "!~",
        "token_type": "BeArEr",
        "expires_in": 31_536_000_u64,
    })
    .to_string();
    let padded = format!("{valid:<32768}");
    let server = fixture::Server::new(vec![(200, padded.clone())]).await;
    let provider = ClientCredentialsProvider::new(
        &server.url,
        "fixture id".into(),
        "fixture secret".into(),
        ProducerScope::Usage,
    )
    .unwrap();
    assert_eq!(provider.token().await.unwrap().bearer(), "!~");
    {
        let calls = server.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        let form = url::form_urlencoded::parse(calls[0].2.as_bytes());
        assert!(form.into_iter().any(|(key, value)| key == "scope"
            && value == "billing:sandbox-usage:write billing:sandbox-usage:read"));
    }

    let longest = "Z".repeat(16_384);
    let limit = fixture::Server::new(vec![fixture::issued(&longest, 3600)]).await;
    assert_eq!(limit.provider().token().await.unwrap().bearer(), longest);

    for (reply, category) in [
        ((200, padded + " "), "response_too_large"),
        ((201, valid.clone()), "endpoint_rejected"),
        (fixture::issued("token", 31_536_001), "malformed_response"),
        (
            fixture::issued(&"X".repeat(16_385), 1),
            "malformed_response",
        ),
        (fixture::issued("value ", 1), "malformed_response"),
    ] {
        let server = fixture::Server::new(vec![reply]).await;
        assert_eq!(
            server.provider().token().await.err(),
            Some(ProducerTokenError::Invalid(format!(
                "producer token {category}"
            ))),
        );
        assert_eq!(server.calls.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn rejected_current_identity_refreshes_once() {
    let server = fixture::Server::new(vec![
        fixture::issued("same", 3600),
        fixture::issued("same", 3600),
    ])
    .await;
    let provider = server.provider();
    let original = provider.token().await.unwrap();
    provider.rejected(&original).await.unwrap().unwrap();
    assert_eq!(
        provider
            .rejected(&original)
            .await
            .unwrap()
            .unwrap()
            .bearer(),
        "same"
    );
    assert_eq!(server.calls.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn temporary_failures_retry_until_the_third_exchange() {
    let server = fixture::Server::new(vec![
        (429, String::new()),
        (599, String::new()),
        fixture::issued("ready", 3600),
    ])
    .await;
    let started = tokio::time::Instant::now();
    assert_eq!(server.provider().token().await.unwrap().bearer(), "ready");
    assert!(started.elapsed() >= Duration::from_millis(300));
    assert_eq!(server.calls.lock().unwrap().len(), 3);

    let mut replies = vec![(503, String::new()); 3];
    replies.push(fixture::issued("after-cooldown", 3600));
    let unavailable = fixture::Server::new(replies).await;
    let shared = unavailable.provider();
    let expected = Some(ProducerTokenError::Retryable(
        "producer token endpoint_unavailable".into(),
    ));
    assert_eq!(shared.token().await.err(), expected);
    assert_eq!(shared.token().await.err(), expected);
    assert_eq!(unavailable.calls.lock().unwrap().len(), 3);
    tokio::time::pause();
    tokio::time::advance(Duration::from_millis(1001)).await;
    tokio::time::resume();
    assert_eq!(shared.token().await.unwrap().bearer(), "after-cooldown");
    assert_eq!(unavailable.calls.lock().unwrap().len(), 4);
}

#[tokio::test(start_paused = true)]
async fn interrupted_refresh_keeps_a_retryable_failure_until_its_deadline() {
    let server = fixture::Server::new(vec![fixture::issued("after-interruption", 3600)]).await;
    let provider = server.provider();
    let mut request = Box::pin(provider.token());
    assert!(futures_util::poll!(&mut request).is_pending());
    drop(request);

    let interrupted = Some(ProducerTokenError::Retryable(
        "producer token refresh interrupted".into(),
    ));
    assert_eq!(provider.token().await.err(), interrupted);
    tokio::time::advance(Duration::from_millis(999)).await;
    assert_eq!(provider.token().await.err(), interrupted);

    tokio::time::advance(Duration::from_millis(1)).await;
    let mut retry = Box::pin(provider.token());
    assert!(futures_util::poll!(&mut retry).is_pending());
}

#[tokio::test]
async fn static_producer_keeps_its_rejection_contract() {
    let provider = StaticTokenProvider("CMA_OAUTH_TEST_UNSET_REFERENCE".into());
    assert_eq!(
        provider.token().await.err(),
        Some(ProducerTokenError::Invalid(
            "producer credential reference is unavailable".into()
        ))
    );
    let previous = ProducerToken::new("fixture".into());
    assert!(provider.rejected(&previous).await.unwrap().is_none());
}

#[tokio::test]
async fn short_token_refresh_preserves_the_fractional_margin() {
    let server = fixture::Server::new(vec![
        fixture::issued("first", 61),
        fixture::issued("second", 61),
    ])
    .await;
    let provider = server.provider();
    assert_eq!(provider.token().await.unwrap().bearer(), "first");
    tokio::time::pause();
    tokio::time::advance(Duration::from_millis(48_850)).await;
    tokio::time::resume();
    assert_eq!(provider.token().await.unwrap().bearer(), "second");
    assert_eq!(server.calls.lock().unwrap().len(), 2);
}
