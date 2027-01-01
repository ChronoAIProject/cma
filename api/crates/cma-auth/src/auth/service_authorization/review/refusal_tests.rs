use super::*;
use crate::auth::test_support::contract_auth;
use axum::body::to_bytes;

fn auth(enabled: bool) -> Arc<AuthState> {
    contract_auth(
        crate::http_projection_fixture::PROJECTION,
        "https://identity.example",
    )
    .with_service_authorization(
        enabled,
        Some(&crate::service_config::ServiceAuthorizationConfig {
            issuer: Url::parse("https://identity.example").unwrap(),
            api_origin: Url::parse("https://api.identity.example").unwrap(),
        }),
    )
}

async fn text(response: Response) -> String {
    let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn owner_pages_keep_status_and_headers_and_keys_keep_exact_json() {
    use RecoveryError::*;
    let sign_in = OwnerLink::sign_in();
    for (error, status, code, detail, instruction) in [
        (Disabled, 404, "disabled", "Service authorization is disabled. Ask the owner to contact the administrator.", "Contact your administrator"),
        (Forbidden, 403, "account_changed", "Ask the owner to sign in to CMA with the same account and check Sandbox use permission.", "Sign in with the account the Agent belongs to"),
        (Invalid, 400, "invalid_request", "Ask the owner to review a valid service request in CMA.", "This link is incomplete"),
        (Changed, 409, "authorization_changed", "The requested services changed. Ask the owner to review a fresh link.", "The requested services changed"),
        (Unknown, 503, "authorization_unknown", "Ask the owner to check service authorization in CMA and try again.", "Nothing was changed. Open this link again in a moment."),
    ] {
        let auth = auth(!matches!(error, Disabled));
        let expected = format!(r#"{{"code":"{code}","detail":"{detail}"}}"#);
        let key = error.owner_action();
        assert_eq!(key.status(), status);
        assert_eq!(key.headers()[header::CONTENT_TYPE], "application/json");
        assert_eq!(key.headers()[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(text(key).await, expected);
        for accept in ["application/json", "application/problem+json", "Application/JSON; charset=utf-8, */*"] {
            let mut headers = HeaderMap::new();
            headers.insert(header::ACCEPT, accept.parse().unwrap());
            let json = OwnerLink::refusal(&auth, &headers, error.owner_action());
            assert_eq!(json.status(), status);
            assert_eq!(json.headers()[header::CONTENT_TYPE], "application/json");
            assert_eq!(text(json).await, expected);
        }
        for accept in ["text/html", "text/html, application/json;q=0", "*/*"] {
            let mut headers = HeaderMap::new();
            headers.insert(header::ACCEPT, accept.parse().unwrap());
            let page = OwnerLink::refusal(&auth, &headers, error.owner_action());
            assert_eq!(page.status(), status);
            for name in [header::CONTENT_TYPE, header::CACHE_CONTROL, header::CONTENT_SECURITY_POLICY, header::REFERRER_POLICY] {
                assert_eq!(page.headers()[&name], sign_in.headers()[&name]);
            }
            assert!(!page.headers().contains_key(header::LOCATION));
            assert!(!page.headers().contains_key(header::SET_COOKIE));
            let html = text(page).await;
            assert!(html.starts_with("<!doctype html>") && html.contains(instruction));
            for forbidden in ["<script", "<form", "Ask the owner", "\"code\"", "contract-client", "api-github"] {
                assert!(!html.contains(forbidden), "{forbidden}");
            }
            assert_eq!(html.contains("Ask the Agent for a new link"), matches!(error, Invalid | Changed));
            assert_eq!(html.contains(r#"href="https://identity.example/settings/consents""#), matches!(error, Unknown));
        }
    }
}

#[tokio::test]
async fn retry_page_never_builds_a_management_link_from_request_headers() {
    let auth = contract_auth(
        crate::http_projection_fixture::PROJECTION,
        "https://identity.example",
    )
    .with_service_authorization(true, None);
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, "unrelated.example".parse().unwrap());
    let page = OwnerLink::refusal(&auth, &headers, RecoveryError::Unknown.owner_action());
    assert_eq!(page.status(), 503);
    let html = text(page).await;
    assert!(html.contains("check your connections at NyxID"));
    assert!(!html.contains("href=") && !html.contains("unrelated.example"));
}
