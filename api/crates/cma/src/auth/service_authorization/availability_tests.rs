use super::*;

#[tokio::test]
async fn disabled_unsupported_unavailable_and_absent_are_conservative() {
    let f = Fixture::new().await;
    let trusted = AuthState::with_store_and_nyxid_public_url(
        AuthMode::Trusted {
            subject: "owner".into(),
        },
        None,
        f.store.clone(),
        Some("https://provider.example".into()),
    )
    .with_service_authorization(Some(
        &cma_am_auth::service_config::ServiceAuthorizationConfig {
            issuer: Url::parse("https://provider.example").unwrap(),
            api_origin: Url::parse("https://api.example").unwrap(),
        },
    ));
    let disabled = app(trusted, CredentialSource::Retained);
    let unsupported = app(
        auth(f.store.clone()).with_service_authorization(None),
        CredentialSource::Retained,
    );
    assert_eq!(
        get(&disabled, &f.cookie, "/auth/service-authorization")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let state = f.start().await;
    f.grants.unavailable.store(true, Ordering::SeqCst);
    let page = body(
        get(
            &f.b,
            &f.cookie,
            &format!("{CALLBACK_PATH}?state={state}&code=revoked"),
        )
        .await,
    )
    .await;
    assert!(page.contains("could not be verified"));
    for (app, expected_url) in [
        (&unsupported, None),
        (&f.b, Some("https://provider.example/settings/consents")),
    ] {
        let account: serde_json::Value = serde_json::from_str(
            &body(get(app, &f.cookie, "/auth/service-authorization").await).await,
        )
        .unwrap();
        assert_eq!(account["status"], "unknown");
        assert_eq!(account["management_url"].as_str(), expected_url);
        assert_eq!(
            start(app, &f.cookie, "https://app.example", "agent", "/")
                .await
                .status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
    f.grants.unavailable.store(false, Ordering::SeqCst);
    *f.grants.account.lock().await = None;
    let account: serde_json::Value = serde_json::from_str(
        &body(get(&f.a, &f.cookie, "/auth/service-authorization").await).await,
    )
    .unwrap();
    assert_eq!(account["status"], "unknown");
    assert_eq!(
        account["management_url"],
        "https://provider.example/settings/consents"
    );
}
