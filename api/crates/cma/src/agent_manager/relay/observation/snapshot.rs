use super::*;

pub(super) fn public_response_snapshot(request: &Request) -> bool {
    request.method() == Method::GET
        && request.headers().get(PROOF).is_none()
        && request
            .uri()
            .path()
            .strip_prefix("/api/v2/responses/")
            .is_some_and(|id| !id.is_empty() && !id.contains('/'))
}

pub(super) async fn response_snapshot_fallback(
    response: Response,
    next: Next,
    request: Request,
) -> Response {
    if response.status() != StatusCode::SERVICE_UNAVAILABLE
        || response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .is_none_or(|value| value != "application/problem+json")
    {
        return response;
    }
    let (parts, body) = response.into_parts();
    let Ok(bytes) = to_bytes(body, 4096).await else {
        return http::unavailable();
    };
    if serde_json::from_slice::<serde_json::Value>(&bytes)
        .is_ok_and(|value| value["code"] == "agent_owner_unavailable")
    {
        // The public snapshot handler reauthorizes the same request and reads
        // durable history. This path creates no subscription or execution.
        return control::durable(next, request).await;
    }
    Response::from_parts(parts, Body::from(bytes))
}
