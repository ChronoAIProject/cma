use super::*;
use crate::auth::{
    persistence::{AuthStore, MemoryAuthStore},
    person_access::proof,
    refresh::{due, refresh_if_needed},
    ProviderMetadata,
};
use axum::{
    http::{header, HeaderMap, StatusCode},
    routing::post,
    Router,
};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine as _,
};
use layer2_core::{Authorization, Capability, SubjectId};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

const SUCCESS: &str = r#"{
    "access_token":"fixture-renewed","token_type":"Bearer","expires_in":300,
    "issued_token_type":"urn:ietf:params:oauth:token-type:access_token",
    "refresh_token":null,"id_token":null,"scope":"openid profile email roles proxy"
}"#;
const ENDED: &str = r#"{"error":"invalid_grant","error_description":"fixture"}"#;
const ISSUER: &str = "https://issuer.example.test";
const BINDING: &str = "fixture-binding+id";
const KEY: &str = "fixture-client-value";

struct Fixture {
    auth: Arc<AuthState>,
    store: Arc<MemoryAuthStore>,
    calls: Arc<Mutex<Vec<(HeaderMap, String)>>>,
    server: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Fixture {
    async fn new(replies: Vec<(u16, &str)>) -> Self {
        Self::serve(replies, None, b"application/json").await
    }

    async fn serve(
        replies: Vec<(u16, &str)>,
        interrupted: Option<usize>,
        content_type: &'static [u8],
    ) -> Self {
        let replies = replies
            .into_iter()
            .map(|(s, b)| (s, b.to_owned()))
            .collect::<Vec<_>>();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local = format!("http://{}", listener.local_addr().unwrap());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let app = Router::new().route(
            "/oauth/token",
            post({
                let calls = calls.clone();
                move |headers: HeaderMap, form: String| {
                    let ((status, body), interrupt) = {
                        let mut calls = calls.lock().unwrap();
                        let index = calls.len();
                        calls.push((headers, form));
                        let reply = replies.get(index).cloned().unwrap_or((500, String::new()));
                        (reply, interrupted == Some(index))
                    };
                    async move {
                        let mut headers = HeaderMap::new();
                        headers.insert(
                            header::CONTENT_TYPE,
                            header::HeaderValue::from_bytes(content_type).unwrap(),
                        );
                        if status == 429 {
                            headers.insert(header::RETRY_AFTER, "2".parse().unwrap());
                        }
                        if status == 307 {
                            headers.insert(header::LOCATION, "/oauth/token".parse().unwrap());
                        }
                        let body = if interrupt {
                            use futures_util::{stream, StreamExt};
                            let prefix = stream::once(async move { Ok(body) });
                            axum::body::Body::from_stream(prefix.chain(stream::once(async {
                                tokio::time::sleep(Duration::from_millis(10)).await;
                                Err::<String, _>(std::io::Error::other("interrupted fixture"))
                            })))
                        } else {
                            axum::body::Body::from(body)
                        };
                        (StatusCode::from_u16(status).unwrap(), headers, body)
                    }
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let store = Arc::new(MemoryAuthStore::default());
        let auth = AuthState::with_store(
            crate::http_projection_fixture::PROJECTION,
            AuthMode::Provider {
                base_url: ISSUER.into(),
                client_id: "fixture-client".into(),
                client_secret: KEY.into(),
                public_url: "https://cma.example.test".into(),
            },
            None,
            store.clone(),
        )
        .with_internal_base_url(Some(&local));
        *auth.metadata.write().await = Some(ProviderMetadata {
            authorization_endpoint: format!("{ISSUER}/authorize"),
            token_endpoint: format!("{ISSUER}/oauth/token?audience=cma"),
            userinfo_endpoint: None,
            introspection_endpoint: None,
        });
        Self {
            auth,
            store,
            calls,
            server,
        }
    }

    async fn seed(&self) -> SubjectAuthState {
        let mut state = SubjectAuthState::new(
            SubjectId::new("owner"),
            Authorization::new([Capability::UseOwnSandboxes]),
            Default::default(),
            Some(DurableSubjectTokens {
                access_token: SecretValue::new("fixture-access".into()),
                refresh_token: None,
                expires_at: SystemTime::now() + Duration::from_secs(30),
            }),
        );
        state.access_handle = Some(AccessHandle {
            binding_id: SecretValue::new(BINDING.into()),
            signing_key: proof::generate_key().unwrap(),
        });
        self.store.put_subject(state.clone()).await.unwrap();
        state
    }

    fn check_request(&self, index: usize) -> (Value, Value) {
        let calls = self.calls.lock().unwrap();
        let (headers, body) = &calls[index];
        assert_eq!(
            headers[header::AUTHORIZATION],
            format!("Basic {}", STANDARD.encode(format!("fixture-client:{KEY}")))
        );
        let form: HashMap<_, _> = url::form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect();
        assert_eq!(form.len(), 3);
        assert_eq!(
            form["grant_type"],
            "urn:ietf:params:oauth:grant-type:token-exchange"
        );
        assert_eq!(
            form["subject_token_type"],
            "urn:nyxid:params:oauth:token-type:binding-id"
        );
        assert_eq!(form["subject_token"], BINDING);
        let mut parts = headers["dpop"].to_str().unwrap().split('.');
        let mut decode = || {
            serde_json::from_slice::<Value>(&URL_SAFE_NO_PAD.decode(parts.next().unwrap()).unwrap())
                .unwrap()
        };
        let header = decode();
        let claims = decode();
        assert_eq!(claims["htm"], "POST");
        assert_eq!(claims["htu"], format!("{ISSUER}/oauth/token"));
        (header["jwk"].clone(), claims["jti"].clone())
    }
}

#[tokio::test]
async fn one_lease_renews_a_binding_for_competing_callers() {
    let f = Fixture::new(vec![(200, SUCCESS)]).await;
    let initial = f.seed().await;
    assert!(due(&initial));
    let start = SystemTime::now();
    let mut left = initial.clone();
    let mut right = initial.clone();
    let (a, b) = tokio::join!(
        refresh_if_needed(&f.auth, &mut left),
        refresh_if_needed(&f.auth, &mut right)
    );
    a.unwrap();
    b.unwrap();
    let stored = f.store.subject(&initial.subject).await.unwrap().unwrap();
    for state in [&left, &right, &stored] {
        assert_eq!(state.incarnation, initial.incarnation);
        assert_eq!(state.access_handle, initial.access_handle);
        assert_eq!(state.token_generation, initial.token_generation + 1);
        assert_eq!(state.authorization, initial.authorization);
        assert!(state.refresh_lease.is_none());
        let tokens = state.tokens.as_ref().unwrap();
        assert_eq!(tokens.access_token.expose(), "fixture-renewed");
        assert!(tokens.refresh_token.is_none());
        assert!(tokens.expires_at >= start + Duration::from_secs(299));
        assert!(tokens.expires_at <= SystemTime::now() + Duration::from_secs(300));
        assert!(!due(state));
    }
    assert_eq!(f.calls.lock().unwrap().len(), 1);
    f.check_request(0);
}

#[tokio::test]
async fn unclear_binding_answers_preserve_custody_and_each_retry_has_a_new_proof() {
    let large = format!(
        r#"{{"error":"invalid_grant","extra":"{}"}}"#,
        "a".repeat(MAX_BYTES)
    );
    let failed = vec![
        (503, ENDED),
        (502, ENDED),
        (500, ENDED),
        (429, ENDED),
        (401, ENDED),
        (403, ENDED),
        (409, ENDED),
        (307, ENDED),
        (200, ENDED),
        (
            200,
            r#"{"access_token":"fixture","token_type":"Bearer","expires_in":300,"error":"invalid_grant"}"#,
        ),
        (201, SUCCESS),
        (400, r#"{"error":"proof_used"}"#),
        (400, r#"{"error":"account_inactive"}"#),
        (400, r#"{"error":"consent_required"}"#),
        (400, r#"{"error":"invalid_grant "}"#),
        (400, r#"{"error":"INVALID_GRANT"}"#),
        (400, r#"{"error":"unknown"}"#),
        (400, r#"{"error":"invalid_grant","error":"unknown"}"#),
        (
            400,
            r#"{"error":"invalid_grant","access_token":"unexpected"}"#,
        ),
        (400, r#"[null,null,null,null,"invalid_grant"]"#),
        (400, r#"{"error":"invalid_grant""#),
        (400, large.as_str()),
        (200, "{"),
        (
            200,
            r#"{"access_token":"","token_type":"Bearer","expires_in":300}"#,
        ),
        (
            200,
            r#"{"access_token":"fixture","token_type":"DPoP","expires_in":300}"#,
        ),
        (
            200,
            r#"{"access_token":"fixture","token_type":"Bearer","expires_in":0}"#,
        ),
        (
            200,
            r#"{"access_token":"fixture","token_type":"Bearer","expires_in":301}"#,
        ),
        (200, r#"{"access_token":"fixture","token_type":"Bearer"}"#),
        (
            200,
            r#"{"access_token":"fixture","token_type":"Bearer","expires_in":300,"issued_token_type":"urn:ietf:params:oauth:token-type:id_token"}"#,
        ),
        (
            400,
            r#"{"error":"invalid_grant","issued_token_type":"unexpected"}"#,
        ),
        (
            200,
            r#"{"access_token":"fixture","token_type":"Bearer","expires_in":300,"refresh_token":"extra"}"#,
        ),
    ];
    let mut replies = failed.clone();
    replies.push((200, SUCCESS));
    let f = Fixture::new(replies).await;
    let initial = f.seed().await;
    let mut state = initial.clone();
    let mut identifiers = std::collections::HashSet::new();
    for (index, (status, _)) in failed.iter().enumerate() {
        let (answer, hint) =
            crate::provider::identity_throttle::capture(refresh_if_needed(&f.auth, &mut state))
                .await;
        let err = answer.unwrap_err();
        assert!(matches!(err, StoreError::Unavailable(_)), "case {index}");
        for secret in [
            BINDING,
            KEY,
            initial.access_handle.as_ref().unwrap().signing_key.expose(),
        ] {
            assert!(!format!("{err:?} {err}").contains(secret));
        }
        assert_eq!(hint, (*status == 429).then_some(2));
        let stored = f.store.subject(&initial.subject).await.unwrap().unwrap();
        for row in [&state, &stored] {
            assert_eq!(row.tokens, initial.tokens);
            assert_eq!(row.access_handle, initial.access_handle);
            assert_eq!(row.authorization, initial.authorization);
            assert_eq!(row.token_generation, initial.token_generation);
            assert!(row.refresh_lease.is_none());
        }
        assert_eq!(f.calls.lock().unwrap().len(), index + 1);
        let (key, id) = f.check_request(index);
        assert_eq!(key, f.check_request(0).0);
        assert!(identifiers.insert(id.as_str().unwrap().to_owned()));
    }
    refresh_if_needed(&f.auth, &mut state).await.unwrap();
    assert_eq!(state.access_handle, initial.access_handle);
    assert_eq!(state.token_generation, initial.token_generation + 1);
    let (key, id) = f.check_request(failed.len());
    assert_eq!(key, f.check_request(0).0);
    assert!(identifiers.insert(id.as_str().unwrap().to_owned()));
}

#[tokio::test]
async fn renewal_checks_the_exact_bearer_type_and_graphic_token_bytes() {
    let mixed = SUCCESS.replace("Bearer", "bEaReR");
    let spaced = mixed.replace("fixture-renewed", "fixture renewed");
    let suffix = mixed.replace("bEaReR", "Bearer ");
    let f = Fixture::new(vec![
        (200, &spaced),
        (200, &suffix),
        (400, r#"{"error":"invalid_grant","token_type":""}"#),
        (200, &mixed),
    ])
    .await;
    let initial = f.seed().await;
    for attempt in 1..=3 {
        assert!(matches!(
            run(&f.auth, &initial).await,
            Err(ExchangeError::Invalid(_))
        ));
        assert_eq!(f.calls.lock().unwrap().len(), attempt);
    }
    assert!(matches!(
        run(&f.auth, &initial).await,
        Ok(Some(tokens)) if tokens.access_token.expose() == "fixture-renewed"
    ));
    assert_eq!(f.calls.lock().unwrap().len(), 4);
}

#[tokio::test]
async fn renewal_rejects_multipart_or_unreadable_headers_even_with_a_valid_token() {
    for (value, rejected) in [
        (b" \tMuLtiPaRt/mixed; boundary=fixture ".as_slice(), true),
        (b"\xff".as_slice(), true),
        (b"application/json".as_slice(), false),
    ] {
        // HTTP transport can strip surrounding whitespace before delivery.
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            header::HeaderValue::from_bytes(value).unwrap(),
        );
        assert_eq!(multipart(&headers), rejected);

        let f = Fixture::serve(vec![(200, SUCCESS)], None, value).await;
        let initial = f.seed().await;
        let result = run(&f.auth, &initial).await;
        if rejected {
            assert!(matches!(result, Err(ExchangeError::Invalid(_))));
        } else {
            assert!(matches!(result, Ok(Some(_))));
        }
        assert_eq!(f.calls.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn interrupted_response_with_a_complete_json_prefix_keeps_renewal_due() {
    for reply in [(400, ENDED), (200, SUCCESS)] {
        let f = Fixture::serve(vec![reply, (200, SUCCESS)], Some(0), b"application/json").await;
        let mut state = f.seed().await;
        let initial = state.clone();
        assert!(refresh_if_needed(&f.auth, &mut state).await.is_err());
        let current = f.store.subject(&state.subject).await.unwrap().unwrap();
        assert_eq!(current.access_handle, initial.access_handle);
        assert_eq!(current.tokens, initial.tokens);
        assert_eq!(current.token_generation, initial.token_generation);
        assert!(current.refresh_lease.is_none() && due(&current));
        assert_eq!(f.calls.lock().unwrap().len(), 1);
        refresh_if_needed(&f.auth, &mut state).await.unwrap();
        assert_eq!(state.token_generation, initial.token_generation + 1);
        assert_ne!(f.check_request(0).1, f.check_request(1).1);
    }
}

#[tokio::test]
async fn disabled_binding_ends_only_this_renewal_on_exact_invalid_grant() {
    let f = Fixture::new(vec![(400, ENDED)]).await;
    let mut state = f.seed().await;
    let original = state.clone();
    refresh_if_needed(&f.auth, &mut state).await.unwrap();
    let stored = f.store.subject(&state.subject).await.unwrap().unwrap();
    for row in [&state, &stored] {
        assert_eq!(row.incarnation, original.incarnation);
        assert_eq!(row.token_generation, original.token_generation + 1);
        assert!(row.refresh_lease.is_none());
        assert_eq!(row.renewal(), Renewal::Absent);
        assert!(row.tokens.is_none() && row.access_handle.is_none());
        assert_eq!(row.authorization, Authorization::none());
    }
    refresh_if_needed(&f.auth, &mut state).await.unwrap();
    assert_eq!(f.calls.lock().unwrap().len(), 1);
    f.check_request(0);
}

#[tokio::test]
async fn a_working_sign_in_wins_and_uses_the_existing_refresh_form() {
    let f = Fixture::new(vec![(200, SUCCESS)]).await;
    let mut state = f.seed().await;
    state.tokens.as_mut().unwrap().refresh_token = Some(SecretValue::new("fixture-refresh".into()));
    f.store.put_subject(state.clone()).await.unwrap();
    assert_eq!(state.renewal(), Renewal::SignIn);
    // Ordinary refresh uses the discovered endpoint directly.
    let internal = f.auth.transport_url(&format!("{ISSUER}/oauth/token"));
    f.auth
        .metadata
        .write()
        .await
        .as_mut()
        .unwrap()
        .token_endpoint = internal;
    refresh_if_needed(&f.auth, &mut state).await.unwrap();
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    let (headers, form) = &calls[0];
    assert!(!headers.contains_key("dpop"));
    assert!(!headers.contains_key(header::AUTHORIZATION));
    let form: HashMap<_, _> = url::form_urlencoded::parse(form.as_bytes())
        .into_owned()
        .collect();
    assert_eq!(form["grant_type"], "refresh_token");
    assert_eq!(form["refresh_token"], "fixture-refresh");
    assert_eq!(form["client_id"], "fixture-client");
    assert_eq!(form["client_secret"], KEY);
    assert_eq!(state.renewal(), Renewal::SignIn);
}

#[tokio::test]
async fn late_handle_answer_cannot_erase_or_replace_a_new_sign_in() {
    use crate::auth::refresh::lease::{acquire, Acquisition};

    for reply in [(400, ENDED), (200, SUCCESS)] {
        let f = Fixture::new(vec![reply]).await;
        let initial = f.seed().await;
        let Acquisition::Owned(claim, held) = acquire(&f.auth, &initial, false).await.unwrap()
        else {
            panic!("expected the initial renewal lease");
        };
        let answer = run(&f.auth, &held)
            .await
            .unwrap_or_else(|_| panic!("expected a complete reply"));
        let signed_in = DurableSubjectTokens {
            access_token: SecretValue::new("fixture-sign-in".into()),
            refresh_token: Some(SecretValue::new("fixture-fresh-refresh".into())),
            expires_at: SystemTime::now() + Duration::from_secs(3600),
        };
        f.auth
            .store_sign_in(
                initial.subject.clone(),
                signed_in.clone(),
                initial.authorization,
                Default::default(),
            )
            .await
            .unwrap();
        assert!(claim.finish(&f.auth, answer).await.unwrap().is_none());
        let stored = f.store.subject(&initial.subject).await.unwrap().unwrap();
        assert_ne!(stored.incarnation, initial.incarnation);
        assert_eq!(stored.tokens.as_ref(), Some(&signed_in));
        assert_eq!(stored.access_handle, initial.access_handle);
        assert_eq!(stored.renewal(), Renewal::SignIn);
    }
}

#[tokio::test]
async fn invalid_signing_key_keeps_the_binding_and_makes_no_provider_post() {
    let f = Fixture::new(vec![]).await;
    let mut state = f.seed().await;
    state.access_handle.as_mut().unwrap().signing_key =
        SecretValue::new("invalid proof material".into());
    f.store.put_subject(state.clone()).await.unwrap();
    let initial = state.clone();
    let err = refresh_if_needed(&f.auth, &mut state).await.unwrap_err();
    assert!(!format!("{err:?}").contains("invalid proof material"));
    assert_eq!(state.access_handle, initial.access_handle);
    assert_eq!(state.tokens, initial.tokens);
    assert_eq!(state.token_generation, initial.token_generation);
    assert!(state.refresh_lease.is_none());
    assert!(f.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_first_exchange_uses_the_lease_immediately_and_failure_keeps_the_five_minute_token() {
    for (status, reply) in [(200, SUCCESS), (503, "{}")] {
        let f = Fixture::new(vec![(status, reply)]).await;
        let mut initial = f.seed().await;
        initial.tokens.as_mut().unwrap().expires_at = SystemTime::now() + Duration::from_secs(300);
        f.store.put_subject(initial.clone()).await.unwrap();
        assert!(!due(&initial));
        let start = tokio::time::Instant::now();
        crate::auth::refresh::renew_first(f.auth.clone(), initial.clone());
        let current = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let row = f.store.subject(&initial.subject).await.unwrap().unwrap();
                if row.revision > initial.revision && row.refresh_lease.is_none() {
                    break row;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(current.revision, initial.revision + 2);
        assert_eq!(current.access_handle, initial.access_handle);
        assert_eq!(current.incarnation, initial.incarnation);
        if status == 200 {
            assert_eq!(current.token_generation, initial.token_generation + 1);
            assert_eq!(
                current.tokens.as_ref().unwrap().access_token.expose(),
                "fixture-renewed"
            );
        } else {
            assert_eq!(current.token_generation, initial.token_generation);
            assert_eq!(current.tokens, initial.tokens);
        }
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(3601)).await;
        assert_eq!(f.calls.lock().unwrap().len(), 1);
        tokio::time::resume();
        f.check_request(0);
    }
}

#[tokio::test]
async fn an_ended_browser_grant_hands_over_once_in_the_same_call() {
    for (status, reply) in [(200, SUCCESS), (400, ENDED), (503, "{}")] {
        let f = Fixture::new(vec![(400, ENDED), (status, reply)]).await;
        let endpoint = f.auth.transport_url(&format!("{ISSUER}/oauth/token"));
        f.auth
            .metadata
            .write()
            .await
            .as_mut()
            .unwrap()
            .token_endpoint = endpoint;
        let mut state = f.seed().await;
        state.tokens.as_mut().unwrap().refresh_token = Some(SecretValue::new("browser".into()));
        f.store.put_subject(state.clone()).await.unwrap();
        let initial = state.clone();
        let result = refresh_if_needed(&f.auth, &mut state).await;
        assert_eq!(result.is_err(), status == 503);
        let stored = f.store.subject(&state.subject).await.unwrap().unwrap();
        assert_eq!(state.tokens, stored.tokens);
        assert_eq!(state.access_handle, stored.access_handle);
        assert_eq!(initial.incarnation, stored.incarnation);
        assert!(stored.refresh_lease.is_none());
        stored.validate().unwrap();
        if status == 400 {
            assert_eq!(stored.renewal(), Renewal::Absent);
            assert!(stored.tokens.is_none() && stored.access_handle.is_none());
            assert_eq!(stored.authorization, Authorization::none());
        } else {
            assert_eq!(stored.renewal(), Renewal::Handle);
            assert_eq!(stored.access_handle, initial.access_handle);
            assert_eq!(stored.authorization, initial.authorization);
            let current = stored.tokens.as_ref().unwrap();
            assert!(current.refresh_token.is_none());
            if status == 200 {
                assert_eq!(current.access_token.expose(), "fixture-renewed");
                assert!(!due(&stored));
            } else {
                assert_eq!(current.access_token.expose(), "fixture-access");
                assert_eq!(current.expires_at, SystemTime::UNIX_EPOCH);
                assert!(due(&stored));
            }
        }
        let calls = f.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert!(calls[0].1.contains("grant_type=refresh_token"));
        assert!(!calls[0].0.contains_key("dpop"));
        assert!(calls[1].0.contains_key("dpop"));
        assert!(calls[1].1.contains("binding-id"));
    }
}

#[tokio::test]
async fn contradictory_application_refusal_during_renewal_keeps_the_offer_and_handle() {
    let body = r#"{"error":"exchange_not_allowed","token_type":"Bearer","expires_in":300}"#;
    let f = Fixture::new(vec![(403, body), (200, SUCCESS)]).await;
    f.auth
        .access_offer
        .observe(crate::person_access::FetchAnswer::Fetched);
    let mut row = f.seed().await;
    let initial = row.clone();
    assert!(f.auth.key_access_offered());
    let result = refresh_if_needed(&f.auth, &mut row).await;
    assert!(f.auth.key_access_offered());
    assert!(matches!(result, Err(StoreError::Unavailable(_))));
    let stored = f.store.subject(&row.subject).await.unwrap().unwrap();
    assert_eq!(stored.token_generation, initial.token_generation);
    assert_eq!(stored.access_handle, initial.access_handle);
    assert_eq!(stored.tokens, initial.tokens);
    assert!(stored.refresh_lease.is_none());
    refresh_if_needed(&f.auth, &mut row).await.unwrap();
    assert_eq!(row.token_generation, initial.token_generation + 1);
    assert_eq!(f.calls.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn repeated_issuance_fields_cannot_disable_renewal() {
    let body = r#"{"error":"exchange_not_allowed","refresh_token":null,"refresh_token":null}"#;
    let f = Fixture::new(vec![(403, body), (200, SUCCESS)]).await;
    f.auth
        .access_offer
        .observe(crate::person_access::FetchAnswer::Fetched);
    let mut row = f.seed().await;
    let initial = row.clone();
    let result = refresh_if_needed(&f.auth, &mut row).await;
    assert!(matches!(result, Err(StoreError::Unavailable(_))));
    assert!(f.auth.key_access_offered());
    let stored = f.store.subject(&row.subject).await.unwrap().unwrap();
    assert_eq!(stored.token_generation, initial.token_generation);
    assert_eq!(stored.access_handle, initial.access_handle);
    assert_eq!(stored.tokens, initial.tokens);
    assert!(stored.refresh_lease.is_none());
    assert_eq!(f.calls.lock().unwrap().len(), 1);
    refresh_if_needed(&f.auth, &mut row).await.unwrap();
    assert_eq!(row.token_generation, initial.token_generation + 1);
    assert_eq!(f.calls.lock().unwrap().len(), 2);
}
