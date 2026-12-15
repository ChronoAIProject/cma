use axum::{extract::Form, http::HeaderMap, routing::post};

use super::*;
use crate::{
    config::SandboxBillingConfig, producer_token::oauth::tests::issued,
    sandbox::funding::standing::wall_ms,
};

#[tokio::test]
#[ignore = "requires isolated synthetic producer inputs"]
async fn production_standing_requests_only_the_standing_oauth_scope() {
    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: "synthetic-owner".into(),
        kind: OwnerKind::User,
    };
    let now = wall_ms().unwrap();
    let expected = reconciler::standing(&owner, now, now + 90_000);
    let standing = expected.clone();
    let oauth_calls = Arc::new(AtomicUsize::new(0));
    let observed_grants = oauth_calls.clone();
    let provider_calls = Arc::new(AtomicUsize::new(0));
    let observed_reads = provider_calls.clone();
    let oauth = post(move |Form(form): Form<HashMap<String, String>>| {
        let observed_grants = observed_grants.clone();
        async move {
            assert!(form
                .get("grant_type")
                .is_some_and(|value| value == "client_credentials"));
            assert!(form
                .get("scope")
                .is_some_and(|value| value == "billing:sandbox-standing:read"));
            let grant = observed_grants.fetch_add(1, Ordering::SeqCst);
            let bearer = if grant == 0 {
                "synthetic-grant-one"
            } else {
                "synthetic-grant-two"
            };
            let (_, body) = issued(bearer, 3600);
            ([("content-type", "application/json")], body)
        }
    });
    let account_standing = get(
        move |Query(query): Query<HashMap<String, String>>, headers: HeaderMap| {
            let standing = standing.clone();
            let observed_reads = observed_reads.clone();
            async move {
                assert_eq!(query.len(), 4);
                assert_eq!(query["owner_issuer"], standing.owner_ref.issuer);
                assert_eq!(query["owner_subject"], standing.owner_ref.subject);
                assert_eq!(query["owner_kind"], "user");
                assert_eq!(query["min_standing_revision"], "41");
                assert_eq!(headers.get_all("authorization").iter().count(), 1);
                let bearer = headers
                    .get("authorization")
                    .and_then(|value| value.to_str().ok());
                if observed_reads.fetch_add(1, Ordering::SeqCst) == 0 {
                    assert!(bearer == Some("Bearer synthetic-grant-one"));
                    StatusCode::UNAUTHORIZED.into_response()
                } else {
                    assert!(bearer == Some("Bearer synthetic-grant-two"));
                    ([("cache-control", "no-store")], axum::Json(standing)).into_response()
                }
            }
        },
    );
    let router = Router::new().route("/oauth/token", oauth).route(
        "/api/v1/billing/sandboxes/account-standing",
        account_standing,
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!(
        "http://{}/api/v1/billing/sandboxes/",
        listener.local_addr().unwrap()
    )
    .parse()
    .unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = StandingClient::new(SandboxFinancialConfig {
        producer: SandboxBillingConfig {
            base_url,
            credential_ref: String::new(),
            client_credentials: Some((
                "CMA_STANDING_FIXTURE_CLIENT_ID".into(),
                "CMA_STANDING_FIXTURE_CLIENT_PROOF".into(),
            )),
            producer_id: "synthetic-producer".into(),
        },
        issuer: owner.issuer.clone(),
        checkout_base: "https://identity.example".parse().unwrap(),
        return_url: "https://cma.example/usage?billing_return=1"
            .parse()
            .unwrap(),
        enforce: false,
    })
    .unwrap();

    let received = client.read(&owner, Some(Decimal(41))).await;
    server.abort();
    assert_eq!(received.unwrap().standing, expected);
    assert_eq!(oauth_calls.load(Ordering::SeqCst), 2);
    assert_eq!(provider_calls.load(Ordering::SeqCst), 2);
}
