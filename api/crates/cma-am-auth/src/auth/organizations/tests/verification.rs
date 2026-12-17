use futures_util::future::join_all;

use super::*;
use axum::{body::Body, http::Request, middleware::from_fn_with_state};
use tower::ServiceExt;

fn request() -> Request<Body> {
    Request::get("/api/v1/organizations")
        .header(header::AUTHORIZATION, "Bearer fixture-credential")
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn organization_choices_use_only_the_current_requests_bearer_verification() {
    let f = Fixture::new().await;
    check_choices(&f, request).await;
}

async fn cookie_requests(f: &Fixture) -> impl Fn() -> Request<Body> {
    use crate::auth::{profile::Profile, AUTH_COOKIE};
    let user = caller();
    f.auth
        .store_sign_in(
            user.subject.clone(),
            crate::DurableSubjectTokens {
                access_token: crate::SecretValue::new("fixture-credential".into()),
                refresh_token: None,
                expires_at: SystemTime::now() + Duration::from_secs(600),
            },
            user.authorization,
            Profile::default(),
        )
        .await
        .unwrap();
    let session = f.auth.issue_browser_login(user.subject).await.unwrap();
    let mut introspection = f.control.introspection.write().await;
    introspection["token_type"] = json!("access");
    introspection["exp"] = json!(
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 300
    );
    move || {
        Request::get("/api/v1/organizations")
            .header(header::COOKIE, format!("{AUTH_COOKIE}={session}"))
            .body(Body::empty())
            .unwrap()
    }
}

#[tokio::test]
async fn organization_choices_use_only_the_current_requests_cookie_verification() {
    let f = Fixture::new().await;
    check_choices(&f, cookie_requests(&f).await).await;
}

async fn check_choices(f: &Fixture, request: impl Fn() -> Request<Body>) {
    f.block_verification().await.add_permits(5);
    let auth = f.auth.clone();
    let app = Router::new()
        .route(
            "/api/v1/organizations",
            get(move |req: Request<Body>| async move {
                let context = req.extensions().get::<CallerContext>().unwrap();
                let token = req
                    .extensions()
                    .get::<layer1_public::DelegatedCredential>()
                    .unwrap();
                let choices = auth
                    .organization_choices(&context.caller, token.value())
                    .await
                    .unwrap();
                choices.len().to_string()
            }),
        )
        .layer(from_fn_with_state(
            f.auth.clone(),
            crate::auth::middleware::attach_subject,
        ));
    for (round, expected) in [(1, "2"), (2, "0")] {
        let response = app.clone().oneshot(request()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            axum::body::to_bytes(response.into_body(), 10)
                .await
                .unwrap(),
            expected
        );
        assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), round);
        assert_eq!(f.control.inventory_calls.load(Ordering::SeqCst), round);
        *f.control.inventory.write().await = json!({"orgs":[]});
    }
}

#[tokio::test]
async fn command_receipt_is_bound_to_its_store_token_and_live_epoch() {
    use crate::auth::identity_lifetime::{command_scope, command_subject};
    let fixture = Fixture::new().await;
    let other = Fixture::new().await;
    fixture.block_verification().await.add_permits(4);
    let credential = "fixture-credential";
    let result = command_scope(
        &fixture.auth,
        async {
            fixture.lookup("org-a").await.unwrap();
            assert!(command_subject(&fixture.auth, credential).is_some());
            assert!(command_subject(&fixture.auth, "other-token").is_none());
            assert!(command_subject(&other.auth, credential).is_none());
            fixture.lookup("org-b").await.unwrap();
            assert_eq!(
                fixture.control.introspection_calls.load(Ordering::SeqCst),
                1
            );
            assert_eq!(fixture.control.lookups.load(Ordering::SeqCst), 2);
            fixture.auth.identity_store.invalidate_token(credential);
            assert!(command_subject(&fixture.auth, credential).is_none());
            Ok(())
        },
        || MembershipError::Unavailable,
    )
    .await;
    assert!(matches!(result, Err(MembershipError::Unavailable)));
    assert!(command_subject(&fixture.auth, credential).is_none());
    fixture.lookup("org-a").await.unwrap();
    assert_eq!(
        fixture.control.introspection_calls.load(Ordering::SeqCst),
        2
    );
}

#[tokio::test]
async fn choices_reverify_changed_or_expired_evidence_and_memberships_always_reverify() {
    check_invalid_organization_evidence(false).await;
    check_invalid_organization_evidence(true).await;
}

async fn check_invalid_organization_evidence(browser: bool) {
    for case in [
        "other-auth",
        "other-token",
        "revoked",
        "expired",
        "membership",
    ] {
        let f = Fixture::new().await;
        f.block_verification().await.add_permits(2);
        let request = if browser {
            (cookie_requests(&f).await)()
        } else {
            request()
        };
        let exp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 60;
        f.control.introspection.write().await["exp"] = json!(exp);
        let other = Fixture::new().await;
        other.block_verification().await.add_permits(1);
        let provider = if case == "other-auth" { &other } else { &f };
        let auth = provider.auth.clone();
        let control = provider.control.clone();
        let app = Router::new()
            .fallback(move || async move {
                *control.introspection.write().await = json!({"active":false});
                let mut credential = "fixture-credential";
                if browser {
                    assert!(crate::auth::identity_lifetime::request_bearer_evidence(
                        &auth, credential,
                    )
                    .is_none());
                }
                match case {
                    "other-token" => credential = "different",
                    "revoked" => auth.identity_store.invalidate_token(credential),
                    "expired" => {
                        tokio::time::pause();
                        tokio::time::advance(Duration::from_secs(61)).await;
                        tokio::time::resume();
                    }
                    _ => {}
                }
                let denied = if case == "membership" {
                    auth.organization_context(&caller(), credential, &SubjectId::new("org-a"))
                        .await
                        .is_err()
                } else {
                    auth.organization_choices(&caller(), credential)
                        .await
                        .is_err()
                };
                assert!(denied, "{case}");
                StatusCode::FORBIDDEN
            })
            .layer(from_fn_with_state(
                f.auth.clone(),
                crate::auth::middleware::attach_subject,
            ));
        assert_eq!(
            app.oneshot(request).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            f.control.introspection_calls.load(Ordering::SeqCst)
                + other.control.introspection_calls.load(Ordering::SeqCst),
            2,
            "{case}"
        );
        assert_eq!(provider.control.inventory_calls.load(Ordering::SeqCst), 0);
        assert_eq!(provider.control.lookups.load(Ordering::SeqCst), 0);
    }
}

impl Fixture {
    pub(super) async fn block_verification(&self) -> Arc<Semaphore> {
        let mut metadata = self.auth.metadata.write().await;
        let metadata = metadata.as_mut().unwrap();
        metadata.introspection_endpoint =
            Some(metadata.token_endpoint.replace("/token", "/introspect"));
        let gate = Arc::new(Semaphore::new(0));
        *self.control.verification_gate.write().await = Some(gate.clone());
        gate
    }
}

#[tokio::test]
async fn overlapping_organization_reads_share_verification_but_keep_memberships_fresh() {
    let fixture = Fixture::new().await;
    let gate = fixture.block_verification().await;
    let requests = join_all((0..8).map(|index| {
        let fixture = &fixture;
        async move {
            if index % 2 == 0 {
                let org = if index == 0 { "org-a" } else { "org-b" };
                let context = fixture.lookup(org).await.unwrap();
                assert_eq!(context.caller.subject, caller().subject);
                assert_eq!(context.memberships[0].organization.as_str(), org);
                assert_eq!(context.memberships[0].role, OrganizationRole::Admin);
                assert!(context.memberships[0].is_current(&context.credential, SystemTime::now()));
            } else {
                let choices = fixture
                    .auth
                    .organization_choices(&caller(), "fixture-credential")
                    .await
                    .unwrap();
                assert_eq!(choices.len(), 2);
            }
        }
    }));
    tokio::pin!(requests);
    // Poll every caller into the held provider verification before allowing it
    // to complete. The final counters detect duplicate work without sleeps.
    assert!(futures_util::poll!(&mut requests).is_pending());
    tokio::time::timeout(Duration::from_secs(2), async {
        tokio::select! {
            _ = &mut requests => panic!("verification must remain held"),
            permit = fixture.control.verification_arrivals.acquire() => permit.unwrap().forget(),
        }
    })
    .await
    .unwrap();
    gate.add_permits(8);
    tokio::time::timeout(Duration::from_secs(2), &mut requests)
        .await
        .unwrap();
    assert_eq!(fixture.control.userinfo_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        fixture.control.introspection_calls.load(Ordering::SeqCst),
        1
    );
    // Choices never substitute for each caller's exact organization lookup.
    assert_eq!(fixture.control.lookups.load(Ordering::SeqCst), 4);
    assert_eq!(fixture.control.inventory_calls.load(Ordering::SeqCst), 4);

    *fixture.control.verification_gate.write().await = None;
    fixture.control.reply.write().await.1 = json!({"your_role":"viewer"});
    let next = fixture.lookup("org-a").await.unwrap();
    assert_eq!(next.memberships[0].role, OrganizationRole::Viewer);
    assert_eq!(fixture.control.userinfo_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        fixture.control.introspection_calls.load(Ordering::SeqCst),
        2
    );
    assert_eq!(fixture.control.lookups.load(Ordering::SeqCst), 5);

    *fixture.control.introspection.write().await = json!({"active":false});
    assert_eq!(
        fixture.lookup("org-a").await,
        Err(MembershipError::Unavailable)
    );
    assert_eq!(fixture.control.userinfo_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        fixture.control.introspection_calls.load(Ordering::SeqCst),
        3
    );
    assert_eq!(fixture.control.lookups.load(Ordering::SeqCst), 5);
}
