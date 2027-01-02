use super::*;
use layer1_public::{rest::personal_services::CreationServices, DelegatedCredential};
use layer2_core::resource_access::CallerContext;
use tokio::sync::Barrier;

#[tokio::test]
async fn first_proxy_message_keeps_its_generation_until_the_handler_responds_even_on_error() {
    for status in [StatusCode::ACCEPTED, StatusCode::UNPROCESSABLE_ENTITY] {
        let f = Fixture::configured(vec![], true).await;
        let gate = Arc::new(Barrier::new(2));
        let handler = gate.clone();
        let auth = f.auth.clone();
        let path = "/api/v1/responses";
        let app = Router::new()
            .route(
                path,
                post(move |Extension(context): Extension<CallerContext>,
                           Extension(credential): Extension<DelegatedCredential>| async move {
                    handler.wait().await;
                    handler.wait().await;
                    auth.proxy_command_authority(&context, credential.value())
                        .await
                        .expect("initial proxy credential must still match the owner's custody");
                    status
                }),
            )
            .layer(axum::middleware::from_fn_with_state(
                f.auth.clone(),
                crate::auth::attach_subject,
            ));
        let mut call = tokio::spawn(async move {
            signed_post(
                &app,
                path,
                &assertion("first-message", Some("session")),
                r#"{"conversation":"fixture","input":"hello"}"#,
            )
            .await
        });
        let owner = request().subject;
        tokio::select! {
            result = &mut call => panic!("message exited before admission with {}", result.unwrap().0),
            reached = tokio::time::timeout(Duration::from_secs(5), gate.wait()) => {
                reached.expect("message handler did not reach the admission barrier");
            }
        }
        // Yield to any spawned renewal while the handler still holds the first token.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let initial = f.store.subject(&owner).await.unwrap().unwrap();
        assert_eq!(initial.token_generation, 1);
        assert!(initial.refresh_lease.is_none());
        assert_eq!(
            initial.tokens.as_ref().unwrap().access_token.expose(),
            personal_token()
        );
        gate.wait().await;
        let (actual, body) = call.await.unwrap();
        assert_eq!(actual, status, "{body}");
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let row = f.store.subject(&owner).await.unwrap().unwrap();
                if row.token_generation > 1 {
                    assert_eq!(row.token_generation, 2);
                    assert_eq!(row.tokens.unwrap().access_token.expose(), renewed_token());
                    assert_eq!(row.incarnation, initial.incarnation);
                    return;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(f.calls.lock().unwrap().posts.len(), 1);
    }
}

#[tokio::test]
async fn initial_refusals_use_creation_defaults_then_the_provider_link_when_selection_is_unavailable(
) {
    let base = "https://issuer.example.test/oauth-consent?app=client";
    for (template, path, body) in [
        (
            "/api/v1/agents/{id}/input",
            "/api/v1/agents/unmanaged/input",
            "{}",
        ),
        ("/api/v1/agents", "/api/v1/agents", "{"),
        (
            "/api/v1/agents/{id}/input",
            "/api/v1/agents/unknown/input",
            "{}",
        ),
    ] {
        for (token, status, code) in [
            (personal_token(), 409, "consent_required"),
            ("nyxid_ag_fixture-one".to_owned(), 403, "person_required"),
        ] {
            for defaults in [true, false] {
                let f = Fixture::new(vec![(
                    status,
                    json!({"error":code,"consent_url":base}).to_string(),
                )])
                .await;
                let mut app = Router::new()
                    .route(template, post(|| async { StatusCode::ACCEPTED }))
                    .layer(axum::middleware::from_fn_with_state(
                        f.auth.clone(),
                        crate::auth::attach_subject,
                    ))
                    .layer(Extension(review_reader()));
                if defaults {
                    app = app.layer(Extension(CreationServices(
                        ["tools", "model", "tools"].map(ServiceId::new).to_vec(),
                    )));
                }
                let (actual, value) = submit(&app, path, &token, body).await;
                assert_eq!(actual.as_u16(), status, "{path} {value}");
                assert_eq!(value["code"], code);
                assert_eq!(
                    value["consent_url"],
                    if defaults { CREATE_LINK } else { base }
                );
                assert!(f.store.subject(&request().subject).await.unwrap().is_none());
            }
        }
    }
}
