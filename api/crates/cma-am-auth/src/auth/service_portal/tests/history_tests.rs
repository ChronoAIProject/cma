use super::*;
use cma_service_auth::NyxIdAuth;

const HISTORY: &str = "/v1/channels/channel/activity/history";
const DISABLED_HISTORY: &str = "/v1/channels/disabled/activity/history";

pub(super) fn routes(auth: NyxIdAuth) -> Router<Arc<Control>> {
    Router::new().route(
        "/v1/channels/{channel}/activity/history",
        get(move |Path(channel): Path<String>, headers: HeaderMap| {
            let auth = auth.clone();
            async move {
                let principal = match auth.authenticate(&headers).await {
                    Ok(principal) => principal,
                    Err(error) => return error.into_response(),
                };
                if let Err(error) = principal.require("cma-eg:channels:read") {
                    return error.into_response();
                }
                match channel.as_str() {
                    "channel" => Json(json!({"items":[]})).into_response(),
                    "disabled" => (
                        StatusCode::SERVICE_UNAVAILABLE,
                        Json(json!({"code":"activity_history_disabled"})),
                    )
                        .into_response(),
                    _ => StatusCode::NOT_FOUND.into_response(),
                }
            }
        }),
    )
}

#[tokio::test]
async fn portal_forwards_retained_activity_range_cursor_and_gateway_status() {
    let fixture = Fixture::new().await;
    let range = format!("{HISTORY}?from=2026-01-01T00%3A00%3A00Z&until=2026-01-02T00%3A00%3A00Z");
    let cursor = format!("{HISTORY}?cursor=fixture%2Bcursor");
    let disabled = format!("{DISABLED_HISTORY}?cursor=fixture%2Bcursor");
    for (path, status, expected) in [
        (&range, StatusCode::OK, json!({"items":[]})),
        (&cursor, StatusCode::OK, json!({"items":[]})),
        (
            &disabled,
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"code":"activity_history_disabled"}),
        ),
    ] {
        let response = fixture.send(fixture.request(Method::GET, path)).await;
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), expected);
    }
    assert_eq!(
        *fixture.control.requests.read().await,
        vec![
            (Method::GET, range),
            (Method::GET, cursor),
            (Method::GET, disabled),
        ]
    );
}

#[tokio::test]
async fn portal_requires_login_and_restricts_history_to_the_read_route() {
    let fixture = Fixture::new().await;
    let mut anonymous = fixture.request(Method::GET, HISTORY);
    anonymous.headers_mut().remove(header::COOKIE);
    assert_eq!(
        fixture.send(anonymous).await.status(),
        StatusCode::UNAUTHORIZED
    );
    for (method, path) in [
        (Method::POST, HISTORY),
        (Method::HEAD, HISTORY),
        (Method::GET, "/v1/channels/channel/activity/history/"),
    ] {
        assert_eq!(
            fixture.send(fixture.request(method, path)).await.status(),
            StatusCode::NOT_FOUND,
            "{path}",
        );
    }
    assert!(fixture.control.requests.read().await.is_empty());
}
