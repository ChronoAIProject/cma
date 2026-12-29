use super::*;

#[tokio::test(start_paused = true)]
async fn concurrent_requests_coalesce_and_fresh_cache_avoids_provider_io() {
    let fixture = Fixture::new().await;
    let token = Signer::primary().token(&claims(now()), "key-1");
    let results =
        futures_util::future::join_all((0..24).map(|_| fixture.verifier.verify(&token))).await;
    assert!(results.into_iter().all(|result| result.is_ok()));
    assert_eq!(fixture.requests(), 1);
    fixture.verifier.verify(&token).await.unwrap();
    assert_eq!(fixture.requests(), 1);
    fixture.expire_cache().await;
    fixture.verifier.verify(&token).await.unwrap();
    assert_eq!(fixture.requests(), 2);
}

#[tokio::test(start_paused = true)]
async fn cached_kid_verifies_while_forged_unknown_kid_refresh_is_held() {
    let fixture = Fixture::new().await;
    let valid = Signer::primary().token(&claims(now()), "key-1");
    fixture.verifier.verify(&valid).await.unwrap();
    fixture.permit_refresh().await;
    fixture.gate.hold();
    let verifier = fixture.verifier.clone();
    let attack =
        tokio::spawn(async move { verifier.verify(&forged_token("attacker-unknown-kid")).await });
    fixture.gate.wait_for_entry().await;
    timeout(Duration::from_millis(100), fixture.verifier.verify(&valid))
        .await
        .expect("cached key must not wait for JWKS")
        .unwrap();
    assert!(!attack.is_finished());
    fixture.gate.release();
    assert_eq!(
        timeout(Duration::from_secs(1), attack)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err(),
        VerifyError::Rejected("signing_key_unknown")
    );
    assert_eq!(fixture.requests(), 2);
}

#[tokio::test(start_paused = true)]
async fn failed_refresh_and_cooldown_keep_cached_kids_available() {
    let fixture = Fixture::new().await;
    let valid = Signer::primary().token(&claims(now()), "key-1");
    fixture.verifier.verify(&valid).await.unwrap();
    fixture.permit_refresh().await;
    *fixture.status.write().await = StatusCode::SERVICE_UNAVAILABLE;
    fixture.gate.hold();
    let verifier = fixture.verifier.clone();
    let starter = tokio::spawn(async move { verifier.verify(&forged_token("unknown-1")).await });
    fixture.gate.wait_for_entry().await;
    timeout(Duration::from_millis(100), fixture.verifier.verify(&valid))
        .await
        .expect("cached key must remain available during a failing refresh")
        .unwrap();
    let unknown = forged_token("unknown-2");
    let mut joiner = std::pin::pin!(fixture.verifier.verify(&unknown));
    assert!(futures_util::poll!(&mut joiner).is_pending());
    fixture.gate.release();
    assert!(matches!(
        timeout(Duration::from_secs(1), starter)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err(),
        VerifyError::Retryable {
            cause: TransportCause::Http503,
            ..
        }
    ));
    assert_eq!(
        timeout(Duration::from_secs(1), joiner)
            .await
            .unwrap()
            .unwrap_err(),
        VerifyError::Rejected("signing_key_unknown")
    );
    fixture.verifier.verify(&valid).await.unwrap();
    assert_eq!(
        fixture
            .verifier
            .verify(&forged_token("unknown-3"))
            .await
            .unwrap_err(),
        VerifyError::Rejected("signing_key_unknown")
    );
    fixture.verifier.verify(&valid).await.unwrap();
    assert_eq!(fixture.requests(), 2);
}

#[tokio::test(start_paused = true)]
async fn concurrent_unknown_kids_join_one_refresh_even_after_cooldown() {
    for past_cooldown in [false, true] {
        let fixture = Fixture::new().await;
        let valid = Signer::primary().token(&claims(now()), "key-1");
        fixture.verifier.verify(&valid).await.unwrap();
        fixture.permit_refresh().await;
        fixture.gate.hold();
        let verifier = fixture.verifier.clone();
        let starter = tokio::spawn(async move { verifier.verify(&forged_token("unknown")).await });
        fixture.gate.wait_for_entry().await;
        if past_cooldown {
            // Keep the flight held past the cooldown, then publish the joiners' key.
            fixture.permit_refresh().await;
            *fixture.body.write().await =
                json!({"keys":[Signer::primary().key("rotated")]}).to_string();
        }
        let tokens: Vec<_> = (0..24)
            .map(|index| {
                forged_token(&if past_cooldown {
                    "rotated".to_owned()
                } else {
                    format!("unknown-{index}")
                })
            })
            .collect();
        let mut joiners = std::pin::pin!(futures_util::future::join_all(
            tokens.iter().map(|token| fixture.verifier.verify(token))
        ));
        assert!(futures_util::poll!(&mut joiners).is_pending());
        assert_eq!(fixture.requests(), 2);
        fixture.gate.release();
        assert_eq!(
            timeout(Duration::from_secs(1), starter)
                .await
                .unwrap()
                .unwrap()
                .unwrap_err(),
            VerifyError::Rejected("signing_key_unknown")
        );
        for result in timeout(Duration::from_secs(1), joiners).await.unwrap() {
            assert_eq!(
                result.unwrap_err(),
                if past_cooldown {
                    VerifyError::Rejected("token_signature")
                } else {
                    VerifyError::Rejected("signing_key_unknown")
                }
            );
        }
        assert_eq!(fixture.requests(), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn cancelling_refresh_starter_still_stores_rotated_keys() {
    let fixture = Fixture::new().await;
    let value = claims(now());
    let old = Signer::primary().token(&value, "key-1");
    let rotated = Signer::rotated().token(&value, "key-2");
    fixture.verifier.verify(&old).await.unwrap();
    fixture.gate.wait_for_completion().await;
    *fixture.body.write().await = json!({"keys":[Signer::rotated().key("key-2")]}).to_string();
    fixture.permit_refresh().await;
    fixture.gate.hold();
    let verifier = fixture.verifier.clone();
    let starter = tokio::spawn(async move { verifier.verify(&forged_token("unknown")).await });
    fixture.gate.wait_for_entry().await;
    starter.abort();
    assert!(starter.await.unwrap_err().is_cancelled());
    fixture.gate.release();
    fixture.gate.wait_for_completion().await;
    // On this current-thread runtime the refresh cannot yield between the
    // fetch completion signal and storing keys. Verify a hit on the first poll.
    let mut lookup = std::pin::pin!(fixture.verifier.verify(&rotated));
    assert!(matches!(
        futures_util::poll!(&mut lookup),
        std::task::Poll::Ready(Ok(_))
    ));
    assert_eq!(fixture.requests(), 2);
}

#[tokio::test(start_paused = true)]
async fn failed_cold_refresh_joiners_keep_original_outage() {
    let fixture = Fixture::new().await;
    *fixture.status.write().await = StatusCode::SERVICE_UNAVAILABLE;
    fixture.gate.hold();
    let verifier = fixture.verifier.clone();
    let starter = tokio::spawn(async move { verifier.verify(&forged_token("unknown-1")).await });
    fixture.gate.wait_for_entry().await;
    let unknown = forged_token("unknown-2");
    let mut joiner = std::pin::pin!(fixture.verifier.verify(&unknown));
    assert!(futures_util::poll!(&mut joiner).is_pending());
    fixture.gate.release();
    assert!(matches!(
        timeout(Duration::from_secs(1), starter)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err(),
        VerifyError::Retryable {
            cause: TransportCause::Http503,
            ..
        }
    ));
    assert!(matches!(
        timeout(Duration::from_secs(1), joiner)
            .await
            .unwrap()
            .unwrap_err(),
        VerifyError::Retryable {
            cause: TransportCause::Http503,
            ..
        }
    ));
    assert_eq!(fixture.requests(), 1);
}

#[tokio::test(start_paused = true)]
async fn dropped_refresh_sender_maps_to_unavailable_and_can_recover() {
    struct PanicOnce(AtomicBool);
    impl Fetcher for PanicOnce {
        fn fetch<'a>(&'a self, _: &'a str, _: usize) -> FetchFuture<'a> {
            Box::pin(async move {
                assert!(
                    !self.0.swap(false, Ordering::SeqCst),
                    "simulate a lost refresh task"
                );
                Ok(key_set().to_string().into_bytes())
            })
        }
    }
    let verifier = Verifier {
        config: config("https://nyx.example/jwks".into()),
        cache: Cache::with_fetcher(
            signing_keys::Config::new(CACHE_TTL, 1),
            KeySet::parse,
            transport_error,
            Arc::new(PanicOnce(AtomicBool::new(true))),
        ),
    };
    let valid = Signer::primary().token(&claims(now()), "key-1");
    assert_eq!(
        verifier.verify(&valid).await.unwrap_err(),
        VerifyError::Unavailable("jwks_refresh")
    );
    assert_eq!(
        verifier.verify(&valid).await.unwrap_err(),
        VerifyError::Unavailable("jwks_refresh_throttled")
    );
    tokio::time::advance(Duration::from_secs(5)).await;
    verifier.verify(&valid).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn bad_signature_for_known_kid_never_refreshes_or_accepts_replacement_key() {
    let fixture = Fixture::new().await;
    let value = claims(now());
    fixture
        .verifier
        .verify(&Signer::primary().token(&value, "key-1"))
        .await
        .unwrap();
    fixture.permit_refresh().await;
    let forged = Signer::rotated().token(&value, "key-1");
    assert_eq!(
        fixture.verifier.verify(&forged).await.unwrap_err(),
        VerifyError::Rejected("token_signature")
    );
    assert_eq!(fixture.requests(), 1);
    let valid = Signer::primary().token(&value, "key-1");
    let mut parts: Vec<_> = valid.split('.').map(str::to_owned).collect();
    let mut altered = value;
    altered["sub"] = json!("another-owner");
    parts[1] = URL_SAFE_NO_PAD.encode(altered.to_string());
    assert_eq!(
        fixture.verifier.verify(&parts.join(".")).await.unwrap_err(),
        VerifyError::Rejected("token_signature")
    );
    assert_eq!(fixture.requests(), 1);
}

#[tokio::test(start_paused = true)]
async fn unknown_key_refresh_is_bounded_even_for_distinct_attacker_kids() {
    let fixture = Fixture::new().await;
    let value = claims(now());
    fixture
        .verifier
        .verify(&Signer::primary().token(&value, "key-1"))
        .await
        .unwrap();
    fixture.permit_refresh().await;
    for kid in ["unknown-1", "unknown-2", "unknown-3", "unknown-1"] {
        assert_eq!(
            fixture
                .verifier
                .verify(&Signer::primary().token(&value, kid))
                .await
                .unwrap_err(),
            VerifyError::Rejected("signing_key_unknown")
        );
    }
    assert_eq!(fixture.requests(), 2);
}

#[tokio::test(start_paused = true)]
async fn rotated_and_retained_keys_work_then_retired_key_stops_working() {
    let fixture = Fixture::new().await;
    let value = claims(now());
    let old = Signer::primary().token(&value, "key-1");
    let new = Signer::rotated().token(&value, "key-2");
    fixture.verifier.verify(&old).await.unwrap();
    *fixture.body.write().await =
        json!({"keys":[Signer::primary().key("key-1"),Signer::rotated().key("key-2")]}).to_string();
    fixture.permit_refresh().await;
    fixture.verifier.verify(&new).await.unwrap();
    fixture.verifier.verify(&old).await.unwrap();
    assert_eq!(fixture.requests(), 2);
    *fixture.body.write().await = json!({"keys":[Signer::rotated().key("key-2")]}).to_string();
    fixture.expire_cache().await;
    fixture.verifier.verify(&new).await.unwrap();
    assert_eq!(
        fixture.verifier.verify(&old).await.unwrap_err(),
        VerifyError::Rejected("signing_key_unknown")
    );
    assert_eq!(fixture.requests(), 3);
}

#[tokio::test(start_paused = true)]
async fn failed_unknown_key_refresh_keeps_fresh_keys_but_never_uses_expired_keys() {
    let fixture = Fixture::new().await;
    let value = claims(now());
    let valid = Signer::primary().token(&value, "key-1");
    fixture.verifier.verify(&valid).await.unwrap();
    *fixture.status.write().await = StatusCode::SERVICE_UNAVAILABLE;
    fixture.permit_refresh().await;
    assert!(matches!(
        fixture
            .verifier
            .verify(&Signer::primary().token(&value, "unknown"))
            .await,
        Err(VerifyError::Retryable {
            cause: TransportCause::Http503,
            ..
        })
    ));
    fixture.verifier.verify(&valid).await.unwrap();
    assert_eq!(fixture.requests(), 2);
    fixture.expire_cache().await;
    assert!(matches!(
        fixture.verifier.verify(&valid).await,
        Err(VerifyError::Retryable {
            cause: TransportCause::Http503,
            ..
        })
    ));
    assert!(matches!(
        fixture.verifier.verify(&valid).await,
        Err(VerifyError::Retryable {
            cause: TransportCause::Http503,
            ..
        })
    ));
    assert_eq!(fixture.requests(), 3);
}

#[tokio::test]
async fn redirects_oversized_responses_and_invalid_provider_keys_fail_closed() {
    let fixture = Fixture::new_http().await;
    let token = Signer::primary().token(&claims(now()), "key-1");
    *fixture.status.write().await = StatusCode::FOUND;
    assert_eq!(
        fixture.verifier.verify(&token).await.unwrap_err(),
        VerifyError::Unavailable("jwks_status")
    );
    assert_eq!(fixture.redirected.load(Ordering::SeqCst), 0);
    *fixture.status.write().await = StatusCode::OK;
    *fixture.body.write().await = " ".repeat(MAX_JWKS_BYTES + 1);
    fixture.permit_refresh().await;
    assert_eq!(
        fixture.verifier.verify(&token).await.unwrap_err(),
        VerifyError::Unavailable("jwks_bounds")
    );
    *fixture.body.write().await =
        json!({"keys":[Signer::primary().key("key-1"),Signer::primary().key("key-1")]}).to_string();
    fixture.permit_refresh().await;
    assert_eq!(
        fixture.verifier.verify(&token).await.unwrap_err(),
        VerifyError::Unavailable("jwks_invalid")
    );
}

#[tokio::test(start_paused = true)]
async fn malformed_and_oversized_tokens_never_fetch_keys() {
    let fixture = Fixture::new().await;
    for token in [
        "".into(),
        "a.b.c.d".into(),
        "*.*.*".into(),
        "a".repeat(MAX_TOKEN_BYTES + 1),
    ] {
        assert!(matches!(
            fixture.verifier.verify(&token).await,
            Err(VerifyError::Rejected(_))
        ));
    }
    assert_eq!(fixture.requests(), 0);
}
