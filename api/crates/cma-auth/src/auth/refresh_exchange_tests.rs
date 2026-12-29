use super::*;
use axum::{
    body::Body,
    http::{header, StatusCode},
    response::IntoResponse,
    routing::post,
    Router,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;

#[tokio::test]
async fn refresh_status_and_body_failures_never_replay_the_post() {
    for (status, body, interrupted, retryable, revoked) in [
        (503, "{}", false, true, false),
        (502, "{}", false, true, false),
        (429, "{}", false, true, false),
        (500, "{}", false, false, false),
        (504, "{}", false, false, false),
        (401, "{}", false, false, false),
        (403, "{}", false, false, false),
        (200, "{", false, false, false),
        (200, "{", true, true, false),
        (200, r#"{"access_token":""}"#, false, false, false),
        (
            200,
            r#"{"access_token":"fixture","expires_in":0}"#,
            false,
            false,
            false,
        ),
        (
            200,
            r#"{"access_token":"fixture","expires_in":18446744073709551615}"#,
            false,
            false,
            false,
        ),
        (400, r#"{"error":"invalid_grant"}"#, false, false, true),
        (400, "{", false, false, false),
        (400, "{", true, true, false),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let calls = Arc::new(AtomicUsize::new(0));
        let app = Router::new().route(
            "/token",
            post({
                let calls = calls.clone();
                move || {
                    let calls = calls.clone();
                    async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        let body = if interrupted {
                            use futures_util::StreamExt;
                            Body::from_stream(
                                futures_util::stream::once(
                                    async move { Ok::<_, std::io::Error>(body) },
                                )
                                .chain(futures_util::stream::once(
                                    async {
                                        tokio::time::sleep(Duration::from_millis(10)).await;
                                        Err::<&str, _>(std::io::Error::other("interrupted fixture"))
                                    },
                                )),
                            )
                        } else {
                            Body::from(body)
                        };
                        (
                            StatusCode::from_u16(status).unwrap(),
                            [(header::RETRY_AFTER, "2")],
                            body,
                        )
                            .into_response()
                    }
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let auth = AuthState::in_memory(
            crate::http_projection_fixture::PROJECTION,
            AuthMode::Provider {
                base_url: base.clone(),
                client_id: "fixture".into(),
                client_secret: "fixture".into(),
                public_url: "https://cma.example.test".into(),
            },
            None,
        );
        *auth.metadata.write().await = Some(crate::auth::ProviderMetadata {
            authorization_endpoint: format!("{base}/authorize"),
            token_endpoint: format!("{base}/token"),
            userinfo_endpoint: None,
            introspection_endpoint: None,
        });
        let state = SubjectAuthState::new(
            layer2_core::SubjectId::new("owner"),
            layer2_core::Authorization::none(),
            crate::auth::profile::Profile::default(),
            Some(DurableSubjectTokens {
                access_token: SecretValue::new("fixture".into()),
                refresh_token: Some(SecretValue::new("renewal".into())),
                expires_at: SystemTime::now(),
            }),
        );
        let (result, hint) = crate::provider::identity_throttle::capture(run(&auth, &state)).await;
        assert_eq!(
            hint, None,
            "exchange must not publish a hint before cleanup"
        );
        if revoked {
            assert!(matches!(result, Ok(None)));
        } else {
            let error = match result {
                Err(error) => error,
                _ => panic!("fault accepted"),
            };
            let (error, hint) =
                crate::provider::identity_throttle::capture(async { error.into_store() }).await;
            assert_eq!(
                matches!(&error, StoreError::Unavailable(text) if text == "identity_provider_unavailable"),
                retryable,
                "status={status}, interrupted={interrupted}"
            );
            assert_eq!(hint, if status == 429 { Some(2) } else { None });
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        server.abort();
    }
}

#[test]
fn only_selected_provider_errors_can_publish_retry_hints() {
    use crate::provider::verification_error::IncompleteReason;
    for error in [
        ProviderError::Transient("timeout"),
        ProviderError::Transient("connection"),
        ProviderError::Incomplete {
            reason: IncompleteReason::BodyTimeout,
            retry_after: None,
        },
        ProviderError::Incomplete {
            reason: IncompleteReason::BodyRead,
            retry_after: None,
        },
    ] {
        assert!(
            matches!(ExchangeError::Provider(error).into_store(), StoreError::Unavailable(text) if text == "identity_provider_unavailable")
        );
    }
    for error in [
        ProviderError::Unavailable("configuration".into()),
        ProviderError::Rejected("invalid".into()),
    ] {
        assert!(
            matches!(ExchangeError::Provider(error).into_store(), StoreError::Unavailable(text) if text != "identity_provider_unavailable")
        );
    }
}

#[tokio::test(start_paused = true)]
async fn incomplete_selection_retains_maximum_hint_and_invalidates_without_revocation() {
    use crate::provider::{identity_throttle, verification_error::IncompleteReason};
    let hint = |seconds: &str| {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(reqwest::header::RETRY_AFTER, seconds.parse().unwrap());
        RetryAfter::from_headers(&headers)
    };
    let original = hint("60");
    for reverse in [false, true] {
        let incomplete: Result<(), _> = Err(ProviderError::Incomplete {
            reason: IncompleteReason::BodyRead,
            retry_after: Some(hint("2")),
        });
        let limited: Result<(), _> = Err(ProviderError::RateLimited(original));
        let selected = if reverse {
            identity_throttle::select(&limited, &incomplete)
        } else {
            identity_throttle::select(&incomplete, &limited)
        }
        .unwrap();
        assert!(
            matches!(selected, ProviderError::Incomplete { retry_after: Some(value), .. } if value == original)
        );
        assert!(selected.invalidates_evidence());
        assert!(selected.http_retryable());
        assert!(matches!(
            selected.command_error(),
            layer2_core::sandbox::agent_io::CommandAuthorizationError::Unavailable
        ));
    }
}
