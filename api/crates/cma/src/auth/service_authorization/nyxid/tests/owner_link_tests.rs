use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{header, Request},
    response::Response,
};
use tower::ServiceExt as _;

const START: &str = "/auth/service-authorization/start";
const ORNN: &str = "00000000-0000-4000-8000-000000000003";
const ORIGIN: &str = "https://app.example";

async fn json_request(app: &Router, bearer: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::post(START)
                .header(header::AUTHORIZATION, format!("Bearer {bearer}"))
                .header(header::HOST, "foreign.example")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    assert!(!response.headers().contains_key(header::LOCATION));
    assert!(!response.headers().contains_key(header::SET_COOKIE));
    let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn visit(app: &Router, url: &str, cookie: &str, action: Option<(&str, &str)>) -> Response {
    let mut request = if let Some((origin, confirm)) = action {
        Request::post(url)
            .header(header::ORIGIN, origin)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(format!("confirm={confirm}")))
            .unwrap()
    } else {
        Request::get(url).body(Body::empty()).unwrap()
    };
    if !cookie.is_empty() {
        request.headers_mut().insert(
            header::COOKIE,
            format!("cma_session={cookie}").parse().unwrap(),
        );
    }
    app.clone().oneshot(request).await.unwrap()
}

async fn review(app: &Router, url: &str, cookie: &str) -> (String, String) {
    let response = visit(app, url, cookie, None).await;
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    assert!(!response.headers().contains_key(header::LOCATION));
    let html = String::from_utf8(
        to_bytes(response.into_body(), 16384)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(!html.contains("https://") && !html.contains("state=") && !html.contains("<script"));
    let confirm = html
        .split_once("name=\"confirm\" value=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap()
        .to_owned();
    (html, confirm)
}

#[tokio::test]
async fn owner_link_only_the_matching_browser_can_start_the_reviewed_consent() {
    let f = Fixture::new().await;
    let app = relogin::app(&f);
    let key = format!("nyxid_ag_{}", random_token());
    let cookie = f
        .auth
        .issue_browser_login(SubjectId::new("owner"))
        .await
        .unwrap();
    let mut input = json!({"target":{"type":"agent","id":"agent"},"return_to":"https://foreign.example/redirect"});
    let (status, first) = json_request(&app, &key, input.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(first["status"], "authorization_required");
    assert_eq!(first.as_object().unwrap().len(), 2);
    let url = first["owner_url"].as_str().unwrap();
    assert!(
        url.starts_with("https://app.example/auth/service-authorization/start?")
            && !url.contains("foreign")
    );
    assert_eq!(visit(&app, url, "", None).await.status(), 401);
    let (html, confirm) = review(&app, url, &cookie).await;
    let mut expired = f
        .store
        .subject(&SubjectId::new("owner"))
        .await
        .unwrap()
        .unwrap();
    let original = expired.clone();
    expired.tokens.as_mut().unwrap().expires_at = SystemTime::UNIX_EPOCH;
    f.store.put_subject(expired).await.unwrap();
    assert!(!visit(&app, url, &cookie, None).await.status().is_success());
    assert!(f.peer.exchange.lock().await.is_empty());
    f.store.put_subject(original).await.unwrap();
    assert!(html.contains("GitHub") && !html.contains("api-drive"));
    assert_eq!(
        visit(
            &app,
            url,
            &cookie,
            Some(("https://other.example", &confirm))
        )
        .await
        .status(),
        403
    );
    *f.peer.consents.lock().await = json!({"consents":[]});
    assert_eq!(
        visit(&app, url, &cookie, Some((ORIGIN, &confirm)))
            .await
            .status(),
        409
    );
    *f.peer.consents.lock().await = json!({"consents":[grant(&[DRIVE],None)]});
    assert_eq!(f.store.login_attempt_count().await, 0);
    assert!(f.peer.exchange.lock().await.is_empty());
    let response = visit(&app, url, &cookie, Some((ORIGIN, &confirm))).await;
    assert_eq!(response.status(), 303);
    let destination = Url::parse(response.headers()[header::LOCATION].to_str().unwrap()).unwrap();
    assert_eq!(destination.host_str(), Some("login.identity.example"));
    let query: BTreeMap<_, _> = destination.query_pairs().into_owned().collect();
    assert_eq!(query["requested_service_ids"], GITHUB);
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(f.store.login_attempt_count().await, 1);

    // Neither opening the link nor a pending attempt proves completion.
    input["owner_url"] = json!(url);
    assert_eq!(
        json_request(&app, &key, input.clone()).await.1["status"],
        "authorization_required"
    );
    *f.peer.consents.lock().await = json!({"consents":[grant(&[DRIVE,GITHUB],None)]});
    let (_, done) = json_request(&app, &key, input.clone()).await;
    assert_eq!(done["status"], "authorized");
    assert_eq!(done["owner_url"], url);
    let page = visit(&app, url, &cookie, None).await;
    let html = String::from_utf8(to_bytes(page.into_body(), 8192).await.unwrap().to_vec()).unwrap();
    assert!(html.contains("already authorized") && !html.contains("<form"));
    f.peer.services.lock().await["services"][1] = service(ORNN, "api-github");
    let (status, error) = json_request(&app, &key, input).await;
    assert_eq!(status, 409);
    assert_eq!(error["code"], "authorization_changed");
    assert_eq!(visit(&app, url, &cookie, None).await.status(), 409);
    assert_eq!(f.store.login_attempt_count().await, 1);
}

#[tokio::test]
async fn owner_link_stays_a_review_page_and_every_confirmation_is_its_own_attempt() {
    let f = Fixture::new().await;
    let app = relogin::app(&f);
    let key = format!("nyxid_ag_{}", random_token());
    let owner = SubjectId::new("owner");
    let cookie = f.auth.issue_browser_login(owner).await.unwrap();
    let input = json!({"target":{"type":"agent","id":"agent"}});
    let (_, link) = json_request(&app, &key, input).await;
    let url = link["owner_url"].as_str().unwrap();
    let (_, confirm) = review(&app, url, &cookie).await;
    let mut states = BTreeSet::new();
    for attempts in 1..=2 {
        let response = visit(&app, url, &cookie, Some((ORIGIN, &confirm))).await;
        assert_eq!(response.status(), 303);
        let location = response.headers()[header::LOCATION].to_str().unwrap();
        let query: BTreeMap<_, _> = Url::parse(location)
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect();
        states.insert(query["state"].clone());
        assert_eq!(f.store.login_attempt_count().await, attempts);
    }
    assert_eq!(states.len(), 2);
}

#[tokio::test]
async fn owner_link_never_redirects_for_a_target_that_changed_during_the_provider_read() {
    let f = Fixture::new().await;
    // The key and the page read the services twice each, and so does the confirmation.
    let connections = cma_connections::test_support::changing_authorization_fixture(5);
    let app = relogin::app_with(&f, connections);
    let key = format!("nyxid_ag_{}", random_token());
    let owner = SubjectId::new("owner");
    let cookie = f.auth.issue_browser_login(owner).await.unwrap();
    let input = json!({"target":{"type":"agent","id":"agent"}});
    let (_, link) = json_request(&app, &key, input).await;
    let url = link["owner_url"].as_str().unwrap();
    let (_, confirm) = review(&app, url, &cookie).await;
    let response = visit(&app, url, &cookie, Some((ORIGIN, &confirm))).await;
    assert_eq!(response.status(), 409);
    assert!(!response.headers().contains_key(header::LOCATION));
    assert_eq!(visit(&app, url, &cookie, None).await.status(), 409);
}

#[tokio::test]
async fn catalog_link_checks_ownership_and_follows_only_ornn() {
    let f = Fixture::new().await;
    const ORG: &str = "00000000-0000-4000-8000-000000000004";
    let mut organization = service(ORG, "ornn-api");
    organization["credential_source"] = json!({"type":"org", "allowed":true});
    f.peer.services.lock().await["services"]
        .as_array_mut()
        .unwrap()
        .extend([organization, service(ORNN, "ornn-api")]);
    *f.peer.consents.lock().await = json!({"consents":[grant(&[ORG],None)]});
    let app = relogin::app(&f);
    let key = format!("nyxid_ag_{}", random_token());
    let mut input = json!({"target":{"type":"agent","id":"agent"},"purpose":"skill_catalog"});
    let (status, first) = json_request(&app, &key, input.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(first["status"], "authorization_required");
    let url = first["owner_url"].as_str().unwrap();
    assert!(url.contains("purpose=skill_catalog"));
    let cookie = f
        .auth
        .issue_browser_login(SubjectId::new("owner"))
        .await
        .unwrap();
    let (html, confirm) = review(&app, url, &cookie).await;
    assert!(html.contains("Ornn skills catalog") && !html.contains("GitHub"));
    // A different provider order must preserve the link and the exact confirmation.
    f.peer.services.lock().await["services"]
        .as_array_mut()
        .unwrap()
        .reverse();
    let (status, reordered) = json_request(&app, &key, input.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(reordered, first);
    assert_eq!(review(&app, url, &cookie).await.1, confirm);
    let tampered = url.replace("&purpose=skill_catalog", "");
    assert_eq!(visit(&app, &tampered, &cookie, None).await.status(), 409);
    assert_eq!(f.store.login_attempt_count().await, 0);
    let response = visit(&app, url, &cookie, Some((ORIGIN, &confirm))).await;
    assert_eq!(response.status(), 303);
    let destination = Url::parse(response.headers()[header::LOCATION].to_str().unwrap()).unwrap();
    let requested: Vec<_> = destination
        .query_pairs()
        .filter(|(k, _)| k == "requested_service_ids")
        .map(|(_, v)| v.into_owned())
        .collect();
    assert_eq!(requested, [ORNN]);
    input["owner_url"] = json!(url);
    *f.peer.consents.lock().await = json!({"consents":[grant(&[ORNN],None)]});
    assert_eq!(
        json_request(&app, &key, input.clone()).await.1["status"],
        "authorized"
    );
    input["purpose"] = Value::Null;
    assert_eq!(json_request(&app, &key, input).await.0, 409);
    for (kind, id, code) in [
        ("agent", "foreign", "connection_target_not_found"),
        ("sandbox", "sandbox", "account_changed"),
    ] {
        let (_, error) = json_request(
            &app,
            &key,
            json!({"target":{"type":kind,"id":id},"purpose":"skill_catalog"}),
        )
        .await;
        assert_eq!(error["code"], code);
        assert!(error["detail"].as_str().unwrap().contains("owner"));
    }
    assert_eq!(f.store.login_attempt_count().await, 1);
}

#[tokio::test]
async fn independent_owner_bearer_still_cannot_use_the_browser_flow() {
    let f = Fixture::new().await;
    let app = relogin::app(&f);
    let bearer = random_token();
    let response = app
        .clone()
        .oneshot(
            Request::get("/auth/service-authorization")
                .header(header::AUTHORIZATION, format!("Bearer {bearer}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 403);
    let input = json!({"target":{"type":"agent","id":"agent"},"return_to":"/"});
    let (status, error) = json_request(&app, &bearer, input).await;
    assert_eq!(status, 403);
    assert_eq!(error, json!({"code":"account_changed"}));
    assert_eq!(f.store.login_attempt_count().await, 0);
}

#[tokio::test]
async fn stale_and_unverifiable_owner_links_offer_recovery_without_exposing_key_errors() {
    let f = Fixture::new().await;
    let app = relogin::app(&f);
    let key = format!("nyxid_ag_{}", random_token());
    let cookie = f
        .auth
        .issue_browser_login(SubjectId::new("owner"))
        .await
        .unwrap();
    let mut input = json!({"target":{"type":"agent","id":"agent"}});
    let (status, link) = json_request(&app, &key, input.clone()).await;
    assert_eq!(status, 200);
    let url = link["owner_url"].as_str().unwrap();
    let (_, confirm) = review(&app, url, &cookie).await;
    input["owner_url"] = json!(url);
    f.peer.services.lock().await["services"][1] = service(ORNN, "api-github");
    for (provider, status, instruction, code, detail) in [
        (
            StatusCode::OK,
            409,
            "Ask the Agent for a new link",
            "authorization_changed",
            "The requested services changed. Ask the owner to review a fresh link.",
        ),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            503,
            "Nothing was changed",
            "authorization_unknown",
            "Ask the owner to check service authorization in CMA and try again.",
        ),
    ] {
        *f.peer.services_status.lock().await = provider;
        let (key_status, error) = json_request(&app, &key, input.clone()).await;
        assert_eq!(key_status, status);
        assert_eq!(error, json!({"code":code,"detail":detail}));
        for action in [None, Some((ORIGIN, confirm.as_str()))] {
            let response = visit(&app, url, &cookie, action).await;
            assert_eq!(response.status(), status);
            assert!(!response.headers().contains_key(header::LOCATION));
            assert_eq!(
                response.headers()[header::CACHE_CONTROL],
                "private, no-store"
            );
            assert!(response.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/html"));
            let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
            let html = std::str::from_utf8(&bytes).unwrap();
            assert!(html.contains(instruction));
            assert_eq!(
                html.contains("https://login.identity.example/settings/consents"),
                status == 503
            );
            for hidden in [
                "<script",
                "<form",
                "Ask the owner",
                code,
                "api-github",
                "GitHub",
                ORNN,
                GITHUB,
                &confirm,
            ] {
                assert!(!html.contains(hidden));
            }
        }
    }
    assert_eq!(f.store.login_attempt_count().await, 0);
    assert!(f.peer.exchange.lock().await.is_empty());
}
