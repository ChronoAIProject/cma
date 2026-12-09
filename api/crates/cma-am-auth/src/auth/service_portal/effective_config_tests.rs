use super::*;
use cma_service_auth::NyxIdAuth;

const SNAPSHOT: &str = "/v1/admin/effective-config";
const SETTINGS: &str = "cma:admin:settings";

pub(super) fn routes(auth: NyxIdAuth) -> Router<Arc<Control>> {
    Router::new().route(
        SNAPSHOT,
        get(
            move |State(control): State<Arc<Control>>, headers: HeaderMap| {
                let auth = auth.clone();
                async move {
                    *control.headers.write().await = headers.clone();
                    let principal = match auth.authenticate(&headers).await {
                        Ok(principal) => principal,
                        Err(error) => return error.into_response(),
                    };
                    if !principal.permissions.iter().any(|grant| grant == SETTINGS) {
                        return StatusCode::FORBIDDEN.into_response();
                    }
                    Json(json!({"service":"event-gateway"})).into_response()
                }
            },
        ),
    )
}

#[tokio::test]
async fn startup_snapshot_uses_browser_custody_and_the_gateway_settings_grant() {
    let f = Fixture::new().await;
    for grant in ["cma-eg:channels:read", "cma-eg:admin", "cma:*"] {
        *f.control.permissions.write().await = vec![grant.into()];
        assert_eq!(
            f.send(f.request(Method::GET, SNAPSHOT)).await.status(),
            StatusCode::FORBIDDEN
        );
    }

    *f.control.permissions.write().await = vec![SETTINGS.into()];
    let response = f.send(f.request(Method::GET, SNAPSHOT)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let bytes = to_bytes(response.into_body(), BODY_LIMIT).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!({"service":"event-gateway"})
    );
    let headers = f.control.headers.read().await;
    assert!(headers.contains_key(header::AUTHORIZATION));
    assert!(!headers.contains_key(header::COOKIE));
}

#[tokio::test]
async fn snapshot_route_rejects_anonymous_reads_and_unlisted_methods_before_forwarding() {
    let f = Fixture::new().await;
    let mut anonymous = f.request(Method::GET, SNAPSHOT);
    anonymous.headers_mut().remove(header::COOKIE);
    assert_eq!(f.send(anonymous).await.status(), StatusCode::UNAUTHORIZED);
    for method in [Method::HEAD, Method::POST, Method::PATCH, Method::DELETE] {
        assert_eq!(
            f.send(f.request(method, SNAPSHOT)).await.status(),
            StatusCode::NOT_FOUND
        );
    }
    assert!(f.control.requests.read().await.is_empty());
}
