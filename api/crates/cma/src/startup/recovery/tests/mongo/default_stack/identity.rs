use axum::{
    extract::Path,
    routing::{get, post},
    Json, Router,
};
use reqwest::{header, StatusCode};
use serde_json::{json, Value};

pub(super) const ACCESS_TOKEN: &str = "synthetic-access";
const SERVICES: [&str; 2] = ["chrono-llm-public", "ornn-api"];

pub(super) fn routes(origin: &str) -> Router {
    let discovery = json!({
        "authorization_endpoint": format!("{origin}/oauth/authorize"),
        "token_endpoint": format!("{origin}/oauth/token"),
        "introspection_endpoint": format!("{origin}/oauth/introspect"),
        "userinfo_endpoint": format!("{origin}/oauth/userinfo"),
    });
    Router::new()
        .route(
            "/.well-known/openid-configuration",
            get(move || async move { Json(discovery) }),
        )
        .route(
            "/oauth/token",
            post(|| async {
                Json(json!({
                    "access_token": ACCESS_TOKEN,
                    "refresh_token": "synthetic-refresh",
                    "expires_in": 3600,
                }))
            }),
        )
        .route("/oauth/userinfo", get(identity))
        .route("/oauth/introspect", post(identity))
        .route(
            "/api/v1/user-services",
            get(|| async {
                Json(json!({"services": SERVICES.map(|service| json!({
                    "id": service,
                    "slug": service,
                    "is_active": true,
                    "credential_source": {"type": "personal"},
                }))}))
            }),
        )
        .route(
            "/api/v1/keys/{service}",
            get(|Path(service): Path<String>| async move {
                assert!(SERVICES.contains(&service.as_str()));
                Json(json!({
                    "id": service,
                    "slug": service,
                    "is_active": true,
                    "status": "active",
                    "connected": true,
                    "credential_missing": false,
                    "credential_source": {"type": "personal"},
                }))
            }),
        )
}

async fn identity() -> Json<Value> {
    Json(json!({
        "active": true,
        "sub": "fixture-owner",
        "name": "Fixture Owner",
        "permissions": ["cma:sandbox:use", "cma:sandbox:create"],
    }))
}

pub(super) async fn sign_in(http: &reqwest::Client, origin: &str) {
    let browser_get = |path: &str| {
        http.get(format!("{origin}{path}"))
            .header("Sec-Fetch-Site", "same-origin")
            .header(header::HOST, "fixture.example")
            .header(header::ORIGIN, "https://fixture.example")
    };
    let login = browser_get("/auth/login").send().await.unwrap();
    assert_eq!(login.status(), StatusCode::SEE_OTHER);
    let authorization =
        reqwest::Url::parse(login.headers()[header::LOCATION].to_str().unwrap()).unwrap();
    let state = authorization
        .query_pairs()
        .find_map(|(name, value)| (name == "state").then_some(value))
        .unwrap();
    let binding = login.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let callback = browser_get("/auth/callback")
        .query(&[("state", state.as_ref()), ("code", "synthetic-code")])
        .header(header::COOKIE, binding)
        .send()
        .await
        .unwrap();
    assert_eq!(callback.status(), StatusCode::SEE_OTHER);
}
