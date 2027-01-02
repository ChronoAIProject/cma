use super::*;
use crate::auth::persistence::{
    test_observer::{ObservedAuthStore, ReadGate},
    DurableSubjectTokens, MemoryAuthStore, SecretValue,
};
use axum::http::{header, HeaderMap};

fn headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        "cma_session=fixture-cookie".parse().unwrap(),
    );
    headers
}
fn login(expired: bool) -> BrowserLogin {
    BrowserLogin {
        id: SecretDigest::identify(AUTH_COOKIE_DOMAIN, "fixture-cookie"),
        subject: SubjectId::new("fixture-owner"),
        expires_at: if expired {
            SystemTime::UNIX_EPOCH
        } else {
            SystemTime::now() + Duration::from_secs(600)
        },
    }
}
fn auth(store: Arc<dyn AuthStore>, joined: bool) -> Arc<AuthState> {
    AuthState::with_store(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Provider {
            base_url: "http://127.0.0.1:1".into(),
            client_id: "fixture".into(),
            client_secret: "fixture-secret".into(),
            public_url: "https://example.test".into(),
        },
        None,
        store,
    )
    .with_browser_session_join(joined)
}

#[tokio::test]
async fn fresh_cookie_submission_classifies_hung_headers_at_the_original_deadline() {
    use crate::auth::identity_retry::{self, SubmissionDeadline};
    use crate::dependency_test_support::{finish, Peer};
    use serde_json::json;

    let mut peer = Peer::start().await;
    let auth = crate::auth::test_support::contract_auth(
        crate::http_projection_fixture::PROJECTION,
        &peer.origin,
    );
    *auth.metadata.write().await = Some(
        serde_json::from_value(json!({
            "authorization_endpoint": format!("{}/authorize", peer.origin),
            "token_endpoint": format!("{}/token", peer.origin),
            "userinfo_endpoint": format!("{}/userinfo", peer.origin),
            "introspection_endpoint": format!("{}/introspect", peer.origin),
        }))
        .unwrap(),
    );
    let login = login(false);
    let state = SubjectAuthState::new(
        login.subject.clone(),
        Authorization::none(),
        Profile::default(),
        Some(DurableSubjectTokens {
            access_token: SecretValue::new("fixture-access".into()),
            refresh_token: None,
            expires_at: SystemTime::now() + Duration::from_secs(3600),
        }),
    );
    tokio::time::pause();
    let deadline = Instant::now() + PROVIDER_VERIFICATION_TIMEOUT;
    tokio::time::advance(Duration::from_millis(100)).await;
    tokio::time::resume();

    let submission = Arc::new(SubmissionDeadline::new(deadline));
    let task = tokio::spawn(SubmissionDeadline::scope(
        Arc::downgrade(&submission),
        async move {
            auth.verify_browser_attempt(
                &login.id,
                &login,
                &state,
                VerificationBudget::FreshBrowser(deadline),
                BearerUse::Submission,
            )
            .await
        },
    ));
    let first = peer.next().await;
    let second = peer.next().await;
    for path in ["/introspect", "/userinfo"] {
        assert!(
            first.uri.path() == path || second.uri.path() == path,
            "the provider must receive both live checks",
        );
    }
    // Both endpoints withhold headers. The caller budget has only the
    // submission's observed admission credit, so the old later provider
    // deadline remains pending when the enclosing verification times out.
    tokio::time::pause();
    let cutoff = submission.until();
    let before = cutoff - Duration::from_millis(10);
    assert!(Instant::now() < before);
    tokio::time::advance(before - Instant::now()).await;
    assert!(!task.is_finished());
    tokio::time::advance(Duration::from_millis(20)).await;
    let result = finish(task).await;
    // Advancing past the deadline lets Tokio round the timer to a whole
    // millisecond. A restarted provider window must still fail this check.
    crate::dependency_test_support::assert_deadline(cutoff + Duration::from_millis(10));
    let Err(CustodyError::Store(error)) = result else {
        panic!("both stalled live checks must return a provider error");
    };
    assert_eq!(error, identity_retry::unavailable());
    assert_eq!(peer.count(), 2);
}

#[tokio::test]
async fn both_readers_preserve_absence_expiry_missing_subject_and_store_failure() {
    for joined in [false, true] {
        let store = Arc::new(MemoryAuthStore::default());
        let observed = Arc::new(ObservedAuthStore::new(store.clone(), Duration::ZERO));
        let auth = auth(observed.clone(), joined);
        assert!(auth.resolve_request(&headers()).await.unwrap().is_none());
        store.put_browser_login(login(true)).await.unwrap();
        assert!(auth.resolve_request(&headers()).await.unwrap().is_none());
        assert!(store
            .browser_login(&login(true).id)
            .await
            .unwrap()
            .is_none());
        store.put_browser_login(login(false)).await.unwrap();
        let resolved = auth.resolve_request(&headers()).await.unwrap().unwrap();
        assert_eq!(resolved.subject, login(false).subject);
        assert_eq!(resolved.authorization, Authorization::none());
        assert!(resolved.delegated_credential.is_none());
        store.set_unavailable(true);
        assert!(matches!(
            auth.resolve_request(&headers()).await,
            Err(StoreError::Unavailable(_))
        ));
        let reads = observed.reads.lock().unwrap();
        let names: Vec<_> = reads.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            if joined {
                vec!["join", "join", "join", "login", "join"]
            } else {
                vec!["login", "login", "login", "subject", "login", "login"]
            }
        );
    }
}

#[tokio::test]
async fn both_readers_recheck_login_before_returning_the_retained_subject() {
    for joined in [false, true] {
        let store = Arc::new(MemoryAuthStore::default());
        let login = login(false);
        store.put_browser_login(login.clone()).await.unwrap();
        let observed = Arc::new(ObservedAuthStore::new(store.clone(), Duration::ZERO));
        let gate = Arc::new(ReadGate::default());
        let operation = if joined { "login" } else { "subject" };
        *observed.held_read.lock().unwrap() = Some((operation, gate.clone()));
        let auth = auth(observed, joined);
        let resolution = tokio::spawn(async move { auth.resolve_request(&headers()).await });
        tokio::time::timeout(Duration::from_secs(2), gate.reached.notified())
            .await
            .unwrap();
        store.delete_browser_login(&login.id).await.unwrap();
        gate.release.notify_one();
        assert!(resolution.await.unwrap().unwrap().is_none());
    }
}

#[tokio::test]
async fn both_readers_reject_crossed_subject_before_provider_work() {
    for joined in [false, true] {
        let store = Arc::new(MemoryAuthStore::default());
        store.put_browser_login(login(false)).await.unwrap();
        store
            .insert_subject(SubjectAuthState::new(
                login(false).subject,
                Authorization::none(),
                Profile::default(),
                None,
            ))
            .await
            .unwrap();
        let mut observed = ObservedAuthStore::new(store, Duration::ZERO);
        observed.wrong_subject = true;
        let auth = auth(Arc::new(observed), joined);
        assert!(matches!(
            auth.resolve_request(&headers()).await,
            Err(StoreError::Malformed(_))
        ));
    }
}

#[tokio::test]
async fn unchanged_custody_consumption_change_fails_closed_without_provider_retry() {
    use axum::{body::Body, http::Request, http::StatusCode, routing::get, Router};
    use cookie_authorization::VerificationKey;
    use futures_util::poll;
    use identity_lifetime::VerificationLifetime;
    use tower::ServiceExt;

    for joined in [false, true] {
        let store = Arc::new(MemoryAuthStore::default());
        let login = login(false);
        let state = SubjectAuthState::new(
            login.subject.clone(),
            Authorization::none(),
            Profile::default(),
            Some(DurableSubjectTokens {
                access_token: SecretValue::new("fixture-access".into()),
                refresh_token: None,
                expires_at: SystemTime::now() + Duration::from_secs(3600),
            }),
        );
        store.put_browser_login(login).await.unwrap();
        store.insert_subject(state.clone()).await.unwrap();
        let observed = Arc::new(ObservedAuthStore::new(store, Duration::ZERO));
        let auth = auth(observed.clone(), joined);
        let tokens = state.tokens.as_ref().unwrap();
        let key = VerificationKey::new(&state, tokens);
        let token_key = auth.identity_store.key(tokens.access_token.expose());
        let epoch = auth.identity_store.token_epoch(&token_key).unwrap();
        let evidence = Arc::new(identity::VerifiedSubject {
            subject: state.subject.clone(),
            permissions: permissions::PermissionEvidence::Active(vec![]),
            profile: Profile::default(),
            independent_commands: false,
            api_expires_at: None,
            token_expires_at: Some(tokens.expires_at),
            agent_key_id: None,
            verification: Some(
                VerificationLifetime::new(token_key, epoch, Some(tokens.expires_at)).unwrap(),
            ),
        });
        let flight = auth.cookie_verifications.acquire(&key).await;
        let publish = tokio::sync::Notify::new();
        let leader = flight.get_or_init(|| async {
            publish.notified().await;
            Ok(evidence)
        });
        tokio::pin!(leader);
        assert!(poll!(&mut leader).is_pending());
        let app = Router::new()
            .route("/probe", get(|| async { StatusCode::OK }))
            .layer(axum::middleware::from_fn_with_state(
                auth.clone(),
                middleware::attach_subject,
            ));
        let response = app.oneshot(
            Request::get("/probe")
                .header(header::COOKIE, "cma_session=fixture-cookie")
                .body(Body::empty())
                .unwrap(),
        );
        tokio::pin!(response);
        assert!(poll!(&mut response).is_pending());
        let final_read = Arc::new(ReadGate::default());
        *observed.held_browser_session_result.lock().unwrap() = Some(final_read.clone());
        publish.notify_one();
        assert!(leader.await.is_ok());
        assert!(poll!(&mut response).is_pending());
        final_read.reached.notified().await;
        auth.identity_store
            .invalidate_token(tokens.access_token.expose());

        // Keep any erroneous retry pending so a provider failure cannot mask it as 503.
        let retry = auth.cookie_verifications.acquire(&key).await;
        let retry_leader = retry.get_or_init(std::future::pending);
        tokio::pin!(retry_leader);
        assert!(poll!(&mut retry_leader).is_pending());
        observed.reads.lock().unwrap().clear();
        final_read.release.notify_one();
        let response = tokio::time::timeout(Duration::from_secs(1), response)
            .await
            .expect("unchanged custody must fail closed without retrying provider verification")
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let reads: Vec<_> = observed
            .reads
            .lock()
            .unwrap()
            .iter()
            .map(|(operation, _)| *operation)
            .collect();
        assert_eq!(reads, vec!["join"]);
    }
}

#[tokio::test]
async fn publication_retry_consumption_change_requires_sign_in_for_usable_successor() {
    use cookie_authorization::VerificationKey;
    use futures_util::poll;
    use identity_lifetime::VerificationLifetime;
    use verification_error::{ProviderVerificationError, VerificationCause, VerificationFailure};

    for joined in [false, true] {
        let store = Arc::new(MemoryAuthStore::default());
        let login = login(false);
        let state = SubjectAuthState::new(
            login.subject.clone(),
            Authorization::none(),
            Profile::default(),
            Some(DurableSubjectTokens {
                access_token: SecretValue::new("fixture-access".into()),
                refresh_token: None,
                expires_at: SystemTime::now() + Duration::from_secs(3600),
            }),
        );
        store.put_browser_login(login).await.unwrap();
        store.insert_subject(state.clone()).await.unwrap();
        let observed = Arc::new(ObservedAuthStore::new(store.clone(), Duration::ZERO));
        let auth = auth(observed.clone(), joined);
        let key = VerificationKey::new(&state, state.tokens.as_ref().unwrap());
        let flight = auth.cookie_verifications.acquire(&key).await;
        let publish = tokio::sync::Notify::new();
        let leader = flight.get_or_init(|| async {
            publish.notified().await;
            Err(VerificationFailure::new(
                ProviderVerificationError::Unavailable("fixture publication changed".into()),
                VerificationCause::PublicationEpochChanged,
            ))
        });
        tokio::pin!(leader);
        assert!(poll!(&mut leader).is_pending());
        let headers = headers();
        let resolution = auth.resolve_request(&headers);
        tokio::pin!(resolution);
        assert!(poll!(&mut resolution).is_pending());

        let mut successor = state.clone();
        successor.revision += 1;
        successor.token_generation += 1;
        successor.tokens.as_mut().unwrap().access_token =
            SecretValue::new("fixture-successor".into());
        store.put_subject(successor.clone()).await.unwrap();
        let tokens = successor.tokens.as_ref().unwrap();
        let key = VerificationKey::new(&successor, tokens);
        let token_key = auth.identity_store.key(tokens.access_token.expose());
        let epoch = auth.identity_store.token_epoch(&token_key).unwrap();
        let evidence = Arc::new(identity::VerifiedSubject {
            subject: successor.subject.clone(),
            permissions: permissions::PermissionEvidence::Active(vec![]),
            profile: Profile::default(),
            independent_commands: false,
            api_expires_at: None,
            token_expires_at: Some(tokens.expires_at),
            agent_key_id: None,
            verification: Some(
                VerificationLifetime::new(token_key, epoch, Some(tokens.expires_at)).unwrap(),
            ),
        });
        let retry = auth.cookie_verifications.acquire(&key).await;
        let publish_retry = tokio::sync::Notify::new();
        let retry_leader = retry.get_or_init(|| async {
            publish_retry.notified().await;
            Ok(evidence)
        });
        tokio::pin!(retry_leader);
        assert!(poll!(&mut retry_leader).is_pending());
        publish.notify_one();
        assert!(leader.await.is_err());
        assert!(poll!(&mut resolution).is_pending());

        let final_read = Arc::new(ReadGate::default());
        *observed.held_browser_session_result.lock().unwrap() = Some(final_read.clone());
        publish_retry.notify_one();
        assert!(retry_leader.await.is_ok());
        assert!(poll!(&mut resolution).is_pending());
        final_read.reached.notified().await;
        auth.identity_store
            .invalidate_token(tokens.access_token.expose());
        final_read.release.notify_one();
        assert!(tokio::time::timeout(Duration::from_secs(1), resolution)
            .await
            .expect("a second authority change must finish the bounded retry")
            .expect("a consumption change during retry must require sign-in, not return 503")
            .is_none());
    }
}

#[tokio::test]
async fn identity_phase_is_scoped_to_resolution_and_keeps_request_labels() {
    use axum::{body::Body, http::Request, routing::get, Router};
    use layer2_core::diagnostic_context::DiagnosticContext;
    use tower::ServiceExt;
    for joined in [false, true] {
        let store = Arc::new(MemoryAuthStore::default());
        store.put_browser_login(login(false)).await.unwrap();
        let observed = Arc::new(ObservedAuthStore::new(store, Duration::ZERO));
        let app = Router::new()
            .route(
                "/probe",
                get(|| async {
                    assert_eq!(DiagnosticContext::current().phase, "handler");
                    "ok"
                }),
            )
            .layer(axum::middleware::from_fn_with_state(
                auth(observed.clone(), joined),
                middleware::attach_subject,
            ));
        let context = DiagnosticContext::current().with_phase("handler");
        let response = context
            .scope(
                app.oneshot(
                    Request::get("/probe")
                        .header(header::COOKIE, "cma_session=fixture-cookie")
                        .body(Body::empty())
                        .unwrap(),
                ),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert!(observed
            .reads
            .lock()
            .unwrap()
            .iter()
            .all(|(_, phase)| *phase == "identity"));
    }
}

struct Standing(Result<bool, layer2_core::account_deletion::AccountDeletionError>);

#[async_trait::async_trait]
impl layer2_core::account_deletion::AccountStanding for Standing {
    async fn erasing(
        &self,
        _: &SubjectId,
    ) -> Result<bool, layer2_core::account_deletion::AccountDeletionError> {
        self.0.clone()
    }

    async fn authoritative(
        &self,
        _: &SubjectId,
    ) -> Result<bool, layer2_core::account_deletion::AccountDeletionError> {
        panic!("browser request gating must use the standing snapshot")
    }
}

#[tokio::test]
async fn both_browser_readers_preserve_deletion_gating_and_fail_closed() {
    use axum::{body::Body, http::Request, http::StatusCode, routing::get, Router};
    use layer2_core::account_deletion::AccountDeletionError;
    use tower::ServiceExt;

    for joined in [false, true] {
        for (standing, expected, code) in [
            (Ok(false), StatusCode::NO_CONTENT, ""),
            (
                Ok(true),
                StatusCode::FORBIDDEN,
                "account_deletion_in_progress",
            ),
            (
                Err(AccountDeletionError::Unavailable),
                StatusCode::SERVICE_UNAVAILABLE,
                "store_failed",
            ),
        ] {
            let store = Arc::new(MemoryAuthStore::default());
            store.put_browser_login(login(false)).await.unwrap();
            let auth = auth(store, joined).with_account_standing(Arc::new(Standing(standing)));
            let app = Router::new()
                .route("/probe", get(|| async { StatusCode::NO_CONTENT }))
                .layer(axum::middleware::from_fn_with_state(
                    auth,
                    middleware::attach_subject,
                ));
            let response = app
                .oneshot(
                    Request::get("/probe")
                        .header(header::COOKIE, "cma_session=fixture-cookie")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), expected, "joined={joined}");
            if !code.is_empty() {
                assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
                let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024)
                    .await
                    .unwrap();
                let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(body["code"], code);
            }
        }
    }
}

#[test]
fn stored_tokens_and_lease_fencing_require_a_strictly_later_expiry() {
    let epoch = SystemTime::UNIX_EPOCH;
    let tick = Duration::from_nanos(1);
    let expiry = epoch + Duration::from_secs(10);
    let mut row = SubjectAuthState::new(
        SubjectId::new("fixture-owner"),
        Authorization::none(),
        Profile::default(),
        Some(DurableSubjectTokens {
            access_token: SecretValue::new("fixture-access".into()),
            refresh_token: None,
            expires_at: expiry,
        }),
    );
    for (now, live) in [
        (expiry + tick, false),
        (expiry, false),
        (expiry - tick, true),
    ] {
        assert_eq!(expiry_is_live(expiry, now), live);
        assert_eq!(row.usable_tokens(now).is_some(), live);
    }
    for (expires_at, valid) in [(epoch - tick, false), (epoch, false), (epoch + tick, true)] {
        row.refresh_lease = Some(crate::SubjectRefreshLease {
            holder: "fixture-holder".into(),
            expires_at,
        });
        if valid {
            assert!(row.validate().is_ok());
        } else {
            assert!(matches!(
                row.validate(),
                Err(layer2_core::StoreError::Malformed(reason)) if reason == "subject auth fencing is invalid"
            ));
        }
    }
}
