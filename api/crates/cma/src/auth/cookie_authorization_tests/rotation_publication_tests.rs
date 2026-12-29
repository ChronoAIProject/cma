use super::*;

#[derive(Clone, Copy, Debug)]
enum PublicationCase {
    SameCredential,
    LocalRefresh,
    RemoteRefresh,
    LocalLogout,
    RemoteLogout,
    NewIncarnation,
    SecondPublicationChange,
    SecondConsumptionChange,
}

#[tokio::test]
async fn browser_publication_change_reverifies_only_the_original_live_login() {
    use PublicationCase::*;
    let permissions = &["cma:sandbox:use"];
    for joined in [false, true] {
        for case in [
            SameCredential,
            LocalRefresh,
            RemoteRefresh,
            LocalLogout,
            RemoteLogout,
            NewIncarnation,
            SecondPublicationChange,
            SecondConsumptionChange,
        ] {
            let refresh = matches!(case, LocalRefresh | RemoteRefresh);
            let second_change = matches!(case, SecondPublicationChange | SecondConsumptionChange);
            let retry = refresh || second_change || matches!(case, SameCredential);
            let (browser, mut state) = Browser::expecting(joined, refresh).await;
            let original_token = state.tokens.as_ref().unwrap().access_token.clone();
            let provider = browser.hold_provider(StatusCode::OK, permissions).await;
            let pending = browser.request(EFFECT, "POST");
            reached(&provider).await;

            if refresh || matches!(case, NewIncarnation) {
                advance(&mut state, SUCCESSOR);
                if matches!(case, NewIncarnation) {
                    state.incarnation = "fixture-new-sign-in".into();
                }
                browser.store(&state).await;
            }
            match case {
                LocalLogout | RemoteLogout => {
                    let app = if matches!(case, LocalLogout) {
                        browser.app.clone()
                    } else {
                        crate::auth::router(
                            AuthState::with_store(
                                crate::auth::http_projection::PROJECTION,
                                AuthMode::Trusted {
                                    subject: "fixture-peer".into(),
                                },
                                None,
                                browser.fixture.store.clone(),
                            )
                            .with_browser_origins(&["https://cma.example.test".parse().unwrap()]),
                        )
                    };
                    assert_eq!(
                        browser
                            .request_on(&app, "/auth/logout", "POST")
                            .await
                            .unwrap()
                            .status(),
                        StatusCode::SEE_OTHER
                    );
                }
                RemoteRefresh => {}
                _ => browser
                    .fixture
                    .auth
                    .invalidate_fixture_token(original_token.expose()),
            }
            let next = browser.hold_provider(StatusCode::OK, permissions).await;
            provider.release.notify_one();
            if retry {
                reached(&next).await;
                assert_eq!(browser.effects.load(Ordering::SeqCst), 0);
                if matches!(case, SecondPublicationChange) {
                    browser
                        .fixture
                        .auth
                        .invalidate_fixture_token(original_token.expose());
                }
                let final_read = matches!(case, SecondConsumptionChange).then(|| {
                    let gate = Arc::new(ReadGate::default());
                    *browser.observed.held_read.lock().unwrap() = Some(("join", gate.clone()));
                    gate
                });
                browser.unhold_provider(permissions).await;
                next.release.notify_one();
                if let Some(gate) = final_read {
                    tokio::time::timeout(Duration::from_secs(2), gate.reached.notified())
                        .await
                        .unwrap();
                    browser
                        .fixture
                        .auth
                        .invalidate_fixture_token(original_token.expose());
                    gate.release.notify_one();
                }
            }

            let accepted = retry && !second_change;
            let response = pending.await.unwrap();
            let expected = if accepted {
                StatusCode::NO_CONTENT
            } else {
                StatusCode::UNAUTHORIZED
            };
            assert_eq!(response.status(), expected, "joined={joined} case={case:?}");
            if !accepted {
                let body = axum::body::to_bytes(response.into_body(), 4096)
                    .await
                    .unwrap();
                let body: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body["code"], "not_authenticated");
            }
            assert_eq!(
                browser.effects.load(Ordering::SeqCst),
                usize::from(accepted)
            );
            assert_eq!(
                browser.fixture.control.requests.load(Ordering::SeqCst),
                if retry { 4 } else { 2 },
                "joined={joined} case={case:?}"
            );
            browser.fixture.assert_unchanged(&state).await;
        }
    }
}

#[tokio::test]
async fn logout_releases_only_the_exact_login_from_durable_custody() {
    let permissions = &["cma:sandbox:use"];
    for joined in [false, true] {
        let (browser, state) = Browser::expecting(joined, false).await;
        let sibling = browser
            .fixture
            .auth
            .issue_browser_login(state.subject.clone())
            .await
            .unwrap();
        let held = browser.hold_provider(StatusCode::OK, permissions).await;
        let surviving = Browser::request_as(&browser.app, &sibling, EFFECT, "POST", None);
        reached(&held).await;
        assert_eq!(
            browser
                .request("/auth/logout", "POST")
                .await
                .unwrap()
                .status(),
            StatusCode::SEE_OTHER
        );
        browser.unhold_provider(permissions).await;
        held.release.notify_one();
        assert_eq!(surviving.await.unwrap().status(), StatusCode::NO_CONTENT);
        assert_eq!(browser.effects.load(Ordering::SeqCst), 1);
        assert_eq!(browser.fixture.control.requests.load(Ordering::SeqCst), 2);
        assert_eq!(
            Browser::request_as(&browser.app, &browser.session, EFFECT, "POST", None)
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );

        let held = browser.hold_provider(StatusCode::OK, permissions).await;
        let revoked = Browser::request_as(&browser.app, &sibling, EFFECT, "POST", None);
        reached(&held).await;
        let final_read = Arc::new(ReadGate::default());
        *browser.observed.held_read.lock().unwrap() = Some(("join", final_read.clone()));
        browser.unhold_provider(permissions).await;
        held.release.notify_one();
        tokio::time::timeout(Duration::from_secs(2), final_read.reached.notified())
            .await
            .unwrap();
        let replica = crate::auth::router(
            AuthState::with_store(
                crate::auth::http_projection::PROJECTION,
                AuthMode::Trusted {
                    subject: "fixture-peer".into(),
                },
                None,
                browser.fixture.store.clone(),
            )
            .with_browser_origins(&["https://cma.example.test".parse().unwrap()]),
        );
        assert_eq!(
            Browser::request_as(&replica, &sibling, "/auth/logout", "POST", None)
                .await
                .unwrap()
                .status(),
            StatusCode::SEE_OTHER
        );
        final_read.release.notify_one();
        assert_eq!(revoked.await.unwrap().status(), StatusCode::UNAUTHORIZED);
        assert_eq!(browser.effects.load(Ordering::SeqCst), 1);
        browser.fixture.assert_unchanged(&state).await;
    }
}
