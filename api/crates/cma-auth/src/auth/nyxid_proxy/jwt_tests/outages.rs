use super::*;
use cma_service_auth::retry_after::RetryAfter;

struct FailureFetcher(TransportFailure, AtomicUsize);
impl Fetcher for FailureFetcher {
    fn fetch<'a>(&'a self, _: &'a str, _: usize) -> FetchFuture<'a> {
        Box::pin(async move {
            self.1.fetch_add(1, Ordering::SeqCst);
            Err(self.0)
        })
    }
}
#[tokio::test(start_paused = true)]
async fn gateway_and_body_failures_preserve_cause_and_cache_floor_for_every_caller() {
    for cause in [
        TransportCause::Timeout,
        TransportCause::Connection,
        TransportCause::Http502,
        TransportCause::Http503,
        TransportCause::BodyTimeout,
        TransportCause::BodyRead,
        TransportCause::Http429,
    ] {
        for seconds in [2, 60] {
            let hint = (cause == TransportCause::Http429)
                .then(|| RetryAfter::after(Duration::from_secs(seconds)));
            let fetcher = Arc::new(FailureFetcher(
                TransportFailure::Transient {
                    cause,
                    retry_after: hint,
                },
                AtomicUsize::new(0),
            ));
            let verifier = Verifier {
                config: config("https://keys.example.test/jwks".into()),
                cache: Cache::with_fetcher(
                    signing_keys::Config::new(CACHE_TTL, 1),
                    KeySet::parse,
                    transport_error,
                    fetcher.clone(),
                ),
            };
            let token = forged_token("key");
            let errors =
                futures_util::future::join_all((0..8).map(|_| verifier.verify(&token))).await;
            let first = errors[0].as_ref().unwrap_err();
            let VerifyError::Retryable {
                cause: actual,
                retry_after,
            } = first
            else {
                panic!("{first:?}")
            };
            assert_eq!(*actual, cause);
            assert_eq!(
                retry_after.seconds(),
                if cause == TransportCause::Http429 {
                    seconds.max(5)
                } else {
                    5
                }
            );
            for error in &errors {
                assert_eq!(error.as_ref().unwrap_err(), first);
            }
            assert_eq!(verifier.verify(&token).await.unwrap_err(), *first);
            assert_eq!(fetcher.1.load(Ordering::SeqCst), 1);
            tokio::time::advance(Duration::from_secs(1)).await;
            let VerifyError::Retryable {
                retry_after: later, ..
            } = verifier.verify(&token).await.unwrap_err()
            else {
                panic!("lost outage")
            };
            assert_eq!(later, *retry_after);
            assert_eq!(fetcher.1.load(Ordering::SeqCst), 1);
        }
    }
}
#[tokio::test]
async fn proxy_callers_retain_the_signing_key_failure_on_fetch_and_cooldown() {
    use crate::auth::{AuthMode, AuthState};
    use layer2_core::dependency_diagnostics::{capture, Dependency, Failure, Reason};

    let fetcher = Arc::new(FailureFetcher(
        TransportFailure::Transient {
            cause: TransportCause::Http503,
            retry_after: None,
        },
        AtomicUsize::new(0),
    ));
    let verifier = Verifier {
        config: config("https://keys.example.test/jwks".into()),
        cache: Cache::with_fetcher(
            signing_keys::Config::new(CACHE_TTL, 1),
            KeySet::parse,
            transport_error,
            fetcher.clone(),
        ),
    };
    let mut auth = AuthState::in_memory(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Trusted {
            subject: "fixture".into(),
        },
        None,
    );
    Arc::get_mut(&mut auth).unwrap().identity_proxy = Some(verifier);
    let mut headers = axum::http::HeaderMap::new();
    let token = Signer::primary().token(&claims(now()), "fixture-key");
    headers.insert(HEADER, token.parse().unwrap());

    for _ in 0..2 {
        let (result, failure) = capture(auth.proxy_request(&headers, false, None, None)).await;
        assert!(matches!(result, Err(ref e) if *e == crate::auth::identity_retry::unavailable()));
        assert_eq!(
            failure,
            Some(Failure::new(
                Dependency::IdentityProvider,
                Reason::UpstreamUnavailable
            ))
        );
    }
    assert_eq!(fetcher.1.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn malformed_keys_never_gain_retry_metadata_in_cooldown() {
    let fixture = Fixture::new().await;
    *fixture.body.write().await = "{".into();
    let token = forged_token("key");
    let errors =
        futures_util::future::join_all((0..8).map(|_| fixture.verifier.verify(&token))).await;
    for error in errors {
        assert_eq!(error.unwrap_err(), VerifyError::Unavailable("jwks_invalid"));
    }
    assert_eq!(
        fixture.verifier.verify(&token).await.unwrap_err(),
        VerifyError::Unavailable("jwks_invalid")
    );
    assert_eq!(fixture.requests(), 1);
}

#[tokio::test]
async fn real_http_gateway_headers_and_interrupted_body_are_classified() {
    use axum::{body::Body, http::header, response::IntoResponse};
    for (status, seconds, interrupted, expected) in [
        (503, "2", false, Some(TransportCause::Http503)),
        (502, "2", false, Some(TransportCause::Http502)),
        (429, "60", false, Some(TransportCause::Http429)),
        (429, "invalid", false, Some(TransportCause::Http429)),
        (200, "2", true, Some(TransportCause::BodyRead)),
        (500, "2", false, None),
        (504, "2", false, None),
        (200, "2", false, None),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/keys", listener.local_addr().unwrap());
        let app = Router::new().route(
            "/keys",
            get(move || async move {
                let body = if interrupted {
                    use futures_util::StreamExt;
                    Body::from_stream(
                        futures_util::stream::once(async { Ok::<_, std::io::Error>("{") }).chain(
                            futures_util::stream::once(async {
                                tokio::time::sleep(Duration::from_millis(10)).await;
                                Err::<&str, _>(std::io::Error::other("interrupted fixture"))
                            }),
                        ),
                    )
                } else {
                    Body::from("{")
                };
                (
                    StatusCode::from_u16(status).unwrap(),
                    [(header::RETRY_AFTER, seconds)],
                    body,
                )
                    .into_response()
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let verifier = Verifier::new(config(url)).unwrap();
        for _ in 0..2 {
            let error = verifier.verify(&forged_token("key")).await.unwrap_err();
            match expected {
                Some(expected) => {
                    let VerifyError::Retryable { cause, retry_after } = error else {
                        panic!("{error:?}")
                    };
                    assert_eq!(cause, expected);
                    assert_eq!(retry_after.seconds(), if seconds == "60" { 60 } else { 5 });
                }
                None => assert!(matches!(error, VerifyError::Unavailable(_))),
            }
        }
        server.abort();
    }
}
