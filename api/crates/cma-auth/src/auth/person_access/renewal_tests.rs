use super::*;
use crate::auth::{
    cookie_authorization::verify_submission, persistence::test_observer::ReadGate, refresh,
};

#[tokio::test]
async fn disabled_provider_skips_even_a_due_credential_before_invalidation_or_claim() {
    let f = Fixture::new(vec![]).await;
    let mut row = f
        .auth
        .publish_access(&request(), None, f.fetch().await)
        .await
        .unwrap();
    row.tokens.as_mut().unwrap().expires_at = SystemTime::UNIX_EPOCH;
    f.store.put_subject(row.clone()).await.unwrap();
    let auth = AuthState::with_store(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Trusted {
            subject: "owner".into(),
        },
        None,
        f.observed.clone(),
    );
    let key = auth
        .identity_store
        .key(row.tokens.as_ref().unwrap().access_token.expose());
    let epoch = auth.identity_store.token_epoch(&key).unwrap();
    f.observed.reads.lock().unwrap().clear();
    assert!(refresh::due(&row));
    refresh::refresh_if_needed(&auth, &mut row).await.unwrap();
    assert!(auth.identity_store.token_current(&key, &epoch));
    assert!(f.observed.reads.lock().unwrap().is_empty());
    assert_eq!(f.calls.lock().unwrap().exchanges, 0);
}

#[tokio::test]
async fn discovery_precedes_each_grant_and_consumes_the_token_body_budget() {
    use crate::dependency_test_support::{assert_deadline, finish, Peer};
    use futures_util::{stream, StreamExt};
    use tokio::time::{advance, pause, resume, Instant};

    for signed in [false, true] {
        let mut peer = Peer::start().await;
        let f = Fixture::new(vec![]).await;
        let mut row = if signed {
            f.auth
                .publish_access(&request(), None, f.fetch().await)
                .await
                .unwrap()
        } else {
            f.sign_in().await;
            f.store.subject(&request().subject).await.unwrap().unwrap()
        };
        let auth = AuthState::with_store(
            crate::http_projection_fixture::PROJECTION,
            AuthMode::Provider {
                base_url: peer.origin.clone(),
                client_id: "fixture".into(),
                client_secret: "fixture".into(),
                public_url: "https://client.example.test".into(),
            },
            None,
            f.observed.clone(),
        );
        let task = tokio::spawn(async move { refresh::refresh(&auth, &mut row, true).await });
        let discovery = peer.next().await;
        assert_eq!(discovery.method, axum::http::Method::GET);
        assert_eq!(discovery.uri.path(), "/.well-known/openid-configuration");
        assert_eq!(peer.count(), 1);
        pause();
        advance(Duration::from_secs(1)).await;
        resume();
        discovery.json(json!({
            "authorization_endpoint":format!("{}/authorize",peer.origin),
            "token_endpoint":format!("{}/renew",peer.origin)
        }));
        let token = peer.next().await;
        assert_eq!(token.method, axum::http::Method::POST);
        assert_eq!(token.uri.path(), "/renew");
        assert_eq!(token.headers.contains_key("dpop"), signed);
        let form: HashMap<_, _> = url::form_urlencoded::parse(&token.body)
            .into_owned()
            .collect();
        assert_eq!(
            form["grant_type"],
            if signed {
                "urn:ietf:params:oauth:grant-type:token-exchange"
            } else {
                "refresh_token"
            }
        );
        let polled = Arc::new(tokio::sync::Notify::new());
        let seen = polled.clone();
        let prefix = stream::once(async move {
            seen.notify_one();
            Ok::<_, std::io::Error>("{")
        });
        token.respond(
            200,
            axum::body::Body::from_stream(prefix.chain(stream::pending())),
        );
        tokio::time::timeout(Duration::from_secs(1), polled.notified())
            .await
            .unwrap();
        assert!(!task.is_finished());
        pause();
        let remaining = Duration::from_millis(1500);
        let deadline = Instant::now() + remaining;
        advance(remaining).await;
        assert!(matches!(
            finish(task).await,
            Err(layer2_core::StoreError::Unavailable(_))
        ));
        assert_deadline(deadline);
        resume();
        assert_eq!(peer.count(), 2);
        let saved = f.store.subject(&request().subject).await.unwrap().unwrap();
        assert!(saved.refresh_lease.is_none());
        assert_eq!(saved.token_generation, 1);
    }
}

// The refusal identifies a credential. The persisted generation may have
// advanced even when the provider returned the same credential twice.
#[tokio::test]
async fn a_new_generation_with_the_same_refused_credential_can_be_renewed_once() {
    let f = Fixture::new(vec![]).await;
    let owner = request().subject;
    let mut row = f
        .auth
        .publish_access(&request(), None, f.fetch().await)
        .await
        .unwrap();
    let refused = row.tokens.as_ref().unwrap().access_token.clone();
    f.calls.lock().unwrap().renewed = Some(refused.expose().to_owned());
    refresh::refresh(&f.auth, &mut row, true).await.unwrap();
    assert_eq!(row.token_generation, 2);
    assert_eq!(row.tokens.as_ref().unwrap().access_token, refused);
    f.calls.lock().unwrap().renewed = None;
    let answer = f
        .auth
        .renew_refused_credential(&owner, &refused)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(answer.expose(), renewed_token());
    assert_eq!(f.calls.lock().unwrap().exchanges, 2);
    assert_eq!(
        f.store
            .subject(&owner)
            .await
            .unwrap()
            .unwrap()
            .token_generation,
        3
    );
}

#[tokio::test]
async fn a_submission_cannot_adopt_a_successor_after_the_assertion_expires() {
    let f = Fixture::configured(vec![], true).await;
    let initial = f
        .auth
        .publish_access(&request(), None, f.fetch().await)
        .await
        .unwrap();
    let mut current = initial.clone();
    refresh::refresh(&f.auth, &mut current, true).await.unwrap();
    let first = Arc::new(ReadGate::default());
    let second = Arc::new(ReadGate::default());
    f.calls.lock().unwrap().held_verification = Some(first.clone());
    let auth = f.auth.clone();
    let expires = SystemTime::now() + Duration::from_secs(1);
    let job = tokio::spawn(async move {
        let mut row = initial;
        let result = verify_submission(&auth, &request().subject, &mut row, expires).await;
        (row.token_generation, result)
    });
    tokio::time::timeout(Duration::from_secs(5), first.reached.notified())
        .await
        .unwrap();
    f.calls.lock().unwrap().held_verification = Some(second.clone());
    first.release.notify_one();
    tokio::time::timeout(Duration::from_secs(5), second.reached.notified())
        .await
        .unwrap();
    assert_eq!(f.calls.lock().unwrap().verification_reads, 2);
    if let Ok(left) = expires.duration_since(SystemTime::now()) {
        tokio::time::sleep(left + Duration::from_millis(1)).await;
    }
    second.release.notify_one();
    let (generation, result) = job.await.unwrap();
    assert!(matches!(
        result,
        Err(layer2_core::StoreError::Unavailable(_))
    ));
    assert_eq!(generation, 1);
    assert_eq!(f.calls.lock().unwrap().exchanges, 1);
}

#[tokio::test]
async fn a_failed_reread_cannot_install_the_providers_answer() {
    let f = Fixture::new(vec![]).await;
    let mut row = f
        .auth
        .publish_access(&request(), None, f.fetch().await)
        .await
        .unwrap();
    let reply = Arc::new(ReadGate::default());
    f.calls.lock().unwrap().held_exchange = Some(reply.clone());
    let auth = f.auth.clone();
    let job = tokio::spawn(async move { refresh::refresh(&auth, &mut row, true).await });
    tokio::time::timeout(Duration::from_secs(5), reply.reached.notified())
        .await
        .unwrap();
    let held = f.store.subject(&request().subject).await.unwrap().unwrap();
    f.observed.fail_subject_read.store(true, Ordering::SeqCst);
    reply.release.notify_one();
    assert!(
        matches!(job.await.unwrap(), Err(layer2_core::StoreError::Unavailable(reason)) if reason == "unreadable subject fixture")
    );
    let saved = f.store.subject(&request().subject).await.unwrap().unwrap();
    assert_eq!(saved.revision, held.revision);
    assert_eq!(saved.tokens, held.tokens);
    assert_eq!(saved.refresh_lease, held.refresh_lease);
    assert_eq!(f.calls.lock().unwrap().exchanges, 1);
}

#[tokio::test]
async fn a_terminal_reply_invalidates_before_the_reread_and_a_failure_releases_before_adoption() {
    for outcome in ["ended", "refused", "renewed"] {
        let f = Fixture::new(vec![]).await;
        let row = f
            .auth
            .publish_access(&request(), None, f.fetch().await)
            .await
            .unwrap();
        let subject = row.subject.clone();
        let store = &f.auth.identity_store;
        let key = store.key(row.tokens.as_ref().unwrap().access_token.expose());
        let epoch = store.token_epoch(&key).unwrap();
        let reply = Arc::new(ReadGate::default());
        {
            let mut calls = f.calls.lock().unwrap();
            calls.held_exchange = Some(reply.clone());
            calls.end_handle = outcome == "ended";
            calls.refuse_handle = outcome == "refused";
        }
        let auth = f.auth.clone();
        let job = tokio::spawn(async move {
            let mut row = row;
            refresh::refresh(&auth, &mut row, true).await?;
            Ok::<_, layer2_core::StoreError>(row)
        });
        tokio::time::timeout(Duration::from_secs(5), reply.reached.notified())
            .await
            .unwrap();
        let mut held = f.store.subject(&subject).await.unwrap().unwrap();
        assert!(held.refresh_lease.is_some());
        assert!(store.token_current(&key, &epoch));
        let read = Arc::new(ReadGate::default());
        *f.observed.held_read.lock().unwrap() = Some(("subject", read.clone()));
        reply.release.notify_one();
        tokio::time::timeout(Duration::from_secs(5), read.reached.notified())
            .await
            .unwrap();
        assert_eq!(store.token_current(&key, &epoch), outcome != "ended");
        assert_eq!(
            f.store.subject(&subject).await.unwrap().unwrap().revision,
            held.revision
        );
        if outcome == "refused" {
            let after = Arc::new(ReadGate::default());
            *f.observed.held_read.lock().unwrap() = Some(("subject", after.clone()));
            read.release.notify_one();
            tokio::time::timeout(Duration::from_secs(5), after.reached.notified())
                .await
                .unwrap();
            let released = f.store.subject(&subject).await.unwrap().unwrap();
            assert!(released.refresh_lease.is_none());
            assert_eq!(released.token_generation, held.token_generation);
            f.sign_in().await;
            after.release.notify_one();
            let winner = job.await.unwrap().unwrap();
            assert_ne!(winner.incarnation, held.incarnation);
            assert_eq!(winner.renewal(), Renewal::SignIn);
        } else {
            held.revision += 1;
            held.profile.display_name = Some("Updated".into());
            f.store.put_subject(held.clone()).await.unwrap();
            read.release.notify_one();
            let saved = job.await.unwrap().unwrap();
            assert_eq!(saved.profile.display_name.as_deref(), Some("Updated"));
            assert_eq!(saved.revision, held.revision + 1);
            assert_eq!(saved.token_generation, held.token_generation + 1);
            assert!(saved.refresh_lease.is_none());
            assert_eq!(saved.tokens.is_none(), outcome == "ended");
        }
        assert_eq!(f.calls.lock().unwrap().exchanges, 1);
    }
}

#[test]
fn a_credential_expired_long_before_the_epoch_is_due_with_or_without_renewal() {
    let mut row = SubjectAuthState::new(
        request().subject,
        Authorization::none(),
        Default::default(),
        Some(DurableSubjectTokens {
            access_token: SecretValue::new("fixture".into()),
            refresh_token: None,
            expires_at: SystemTime::UNIX_EPOCH - Duration::from_secs(2_000_000_000),
        }),
    );
    assert!(refresh::due(&row));
    row.tokens.as_mut().unwrap().refresh_token = Some(SecretValue::new("refresh".into()));
    assert!(refresh::due(&row));
    row.tokens = None;
    assert!(!refresh::due(&row));
}

#[test]
fn stored_credentials_keep_exact_expiry_and_the_missing_token_error_precedes_fencing() {
    let expiry = SystemTime::UNIX_EPOCH + Duration::from_secs(2);
    let before = expiry - Duration::from_nanos(1);
    let mut row = SubjectAuthState::new(
        request().subject,
        Authorization::none(),
        Default::default(),
        Some(DurableSubjectTokens {
            access_token: SecretValue::new("fixture".into()),
            refresh_token: Some(SecretValue::new(" \t".into())),
            expires_at: expiry,
        }),
    );
    row.access_handle = Some(crate::AccessHandle {
        binding_id: SecretValue::new("binding".into()),
        signing_key: SecretValue::new("key".into()),
    });
    assert_eq!(row.renewal(), Renewal::Handle);
    assert!(row.usable_tokens(before).is_some());
    assert!(row.usable_tokens(expiry).is_none());
    row.tokens.as_mut().unwrap().access_token = SecretValue::new(" \t".into());
    assert!(row.usable_tokens(before).is_none());
    row.incarnation = " \t".into();
    assert!(
        matches!(row.validate(), Err(layer2_core::StoreError::Malformed(reason)) if reason == "subject auth fencing is invalid")
    );
    row.tokens = None;
    assert!(
        matches!(row.validate(), Err(layer2_core::StoreError::Malformed(reason)) if reason == "subject access token is missing")
    );
}
