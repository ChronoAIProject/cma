use super::*;
use axum::{body::Body, extract::Request, routing::patch, Extension};
use tower::ServiceExt;

#[tokio::test]
async fn settings_use_one_browser_verification_scoped_to_the_exact_local_patch() {
    let f = Fixture::new(crate::http_projection_fixture::PROJECTION, true).await;
    let app = Router::new()
        .route(
            "/api/v1/agents/{id}/settings",
            patch(
                |Extension(proof): Extension<BrowserRelayProof>| async move {
                    let mut response = axum::response::Response::new(Body::empty());
                    response.extensions_mut().insert(proof);
                    response
                },
            ),
        )
        .layer(axum::middleware::from_fn_with_state(
            f.auth.clone(),
            crate::auth::attach_subject,
        ));
    let uri = "/api/v1/agents/fixture/settings".parse::<Uri>().unwrap();
    let mut request = Request::builder()
        .method(Method::PATCH)
        .uri(uri.clone())
        .body(Body::empty())
        .unwrap();
    *request.headers_mut() = f.headers.clone();
    let before = f.provider_calls();
    let mut response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let proof = response
        .extensions_mut()
        .remove::<BrowserRelayProof>()
        .unwrap();
    assert!(proof.matches(&Method::PATCH, &uri));
    assert!(!proof.matches(&Method::GET, &uri));
    for other in [
        "/api/v1/agents/other/settings",
        "/api/v1/agents/fixture/settings?other=1",
        "/api/v1/agents/fixture/preferences",
    ] {
        assert!(!proof.matches(&Method::PATCH, &other.parse().unwrap()));
    }
    let caller = f.verify_captured(&proof).await.unwrap();
    caller.current().await.unwrap();
    assert_eq!(f.provider_calls(), (before.0 + 1, before.1 + 1));
    assert!(matches!(
        proof.peer_claim(&f.auth, &Method::PATCH, &uri).await,
        Err(StatusCode::UNAUTHORIZED)
    ));
    f.logout().await;
    assert_eq!(caller.current().await, Err(StatusCode::UNAUTHORIZED));
    assert!(matches!(
        f.verify_captured(&proof).await,
        Err(StatusCode::UNAUTHORIZED)
    ));
}
