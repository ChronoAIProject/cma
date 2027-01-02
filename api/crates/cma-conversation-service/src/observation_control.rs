//! Control admission is independent of optional observer admission.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_control_spec.rs");

// Rule — Only POST to the exact run endpoint carries an approval reply.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_route_rule(method, path, result)))]
pub fn approval_route(method: &str, path: &str) -> bool {
    method == "POST" && path == "/api/v1/agui/run"
}

// Rule — At least one array element is necessary and sufficient even if it is null.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resume_items_rule(items, result)))]
pub fn resume_items(items: Option<usize>) -> bool {
    matches!(items, Some(size) if size > 0)
}

// Rule — Select exactly the lower-case decoded follow field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures follow_key_rule(name, result)))]
pub fn follow_key(name: &str) -> bool {
    name == "follow"
}

// Rule — Only GET of the exact events path can request a replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures events_route_rule(method, path, result)))]
pub fn events_route(method: &str, path: &str) -> bool {
    method == "GET" && path == "/api/v1/agui/events"
}

// Rule — The decoded follow list must contain exactly one value and it must be false.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bounded_replay_rule(first, second, result)))]
pub fn bounded_replay(first: Option<&str>, second: Option<&str>) -> bool {
    matches!(first, Some(value) if value == "false") && second.is_none()
}

// Rule — Only HTTP 429 may need bounded reading before a local retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspect_reply_rule(status, result)))]
pub fn inspect_reply(status: u16) -> bool {
    status == 429
}

// Rule — Only the exact remote observer-capacity code permits local control admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observer_refusal_rule(code, result)))]
pub fn observer_refusal(code: Option<&str>) -> bool {
    matches!(code, Some(reason) if reason == "relay_observer_capacity_exhausted")
}

use crate::observation_query_policy::observation_unique_query_index;
use axum::{
    body::{to_bytes, Body},
    extract::Request,
    middleware::Next,
    response::Response,
};

// formal: core — Decode the existing JSON array only after the checked run route and supply its observed length. | observation_control::resume_items
pub fn approval_reply(request: &Request, body: &[u8]) -> bool {
    if !approval_route(request.method().as_str(), request.uri().path()) {
        return false;
    }
    let input = serde_json::from_slice::<serde_json::Value>(body).ok();
    let items = input
        .as_ref()
        .and_then(|value| value.get("resume"))
        .and_then(|value| value.as_array());
    resume_items(items.map(Vec::len))
}

// formal: core — Decode the sole exact follow value after the checked event request and require literal false. | observation_control::bounded_replay
pub fn finite_agui_replay(request: &Request) -> bool {
    let method = request.method().as_str();
    let path = request.uri().path();
    if !events_route(method, path) {
        return false;
    }
    let Ok(follow) = read_unique_query_value(request.uri(), "follow") else {
        return false;
    };
    bounded_replay(follow.as_deref(), None)
}

// formal: core — Observe the original decoded key sequence and return the value at its exact checked index. | observation_query_policy::observation_unique_query_index
pub(crate) fn read_unique_query_value(uri: &axum::http::Uri, name: &str) -> Result<Option<String>, ()> {
    let url = reqwest::Url::parse(&format!("http://read.invalid{uri}")).map_err(|_| ())?;
    let mut pairs: Vec<_> = url.query_pairs().collect();
    let index = {
        let keys: Vec<&str> = pairs.iter().map(|(key, _)| key.as_ref()).collect();
        observation_unique_query_index(&keys, name)
    };
    Ok(index.map(|index| pairs.swap_remove(index).1.into_owned()))
}

pub use crate::agent_observation::durable_read_scope as durable;

// formal: core — Buffer only the indicated transport refusal and dispatch locally only for the exact observer response. | observation_control::observer_refusal
pub async fn remote_fallback(
    response: Response,
    next: Next,
    request: Request,
    unavailable: fn() -> Response,
) -> Response {
    if !inspect_reply(response.status().as_u16()) {
        return response;
    }
    let (parts, body) = response.into_parts();
    let bytes = match to_bytes(body, 4096).await {
        Ok(bytes) => bytes,
        Err(_) => return unavailable(),
    };
    // Other errors preserve the original response and receipt.
    let parsed = serde_json::from_slice::<serde_json::Value>(&bytes).ok();
    let code = parsed
        .as_ref()
        .and_then(|value| value.get("code"))
        .and_then(|value| value.as_str());
    if observer_refusal(code) {
        return durable(next.run(request)).await;
    }
    Response::from_parts(parts, Body::from(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        http::{Method, StatusCode},
        response::IntoResponse,
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn only_proven_remote_observer_refusal_reaches_local_control_admission() {
        for (status, code, fallback) in [
            (
                StatusCode::TOO_MANY_REQUESTS,
                "relay_observer_capacity_exhausted",
                true,
            ),
            (StatusCode::TOO_MANY_REQUESTS, "input_rate_limited", false),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "agent_owner_unavailable",
                false,
            ),
            (StatusCode::OK, "accepted", false),
        ] {
            let app = axum::Router::new()
                .route("/", axum::routing::post(|| async { "local control" }))
                .layer(axum::middleware::from_fn(
                    move |request: Request, next: Next| async move {
                        let mut response =
                            (status, axum::Json(serde_json::json!({"code":code}))).into_response();
                        response
                            .headers_mut()
                            .insert("x-cma-command-id", "original-receipt".parse().unwrap());
                        remote_fallback(response, next, request, || {
                            StatusCode::SERVICE_UNAVAILABLE.into_response()
                        })
                        .await
                    },
                ));
            let response = app
                .oneshot(Request::post("/").body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                if fallback { StatusCode::OK } else { status }
            );
            if !fallback {
                assert_eq!(response.headers()["x-cma-command-id"], "original-receipt");
            }
            let body = to_bytes(response.into_body(), 4096).await.unwrap();
            if fallback {
                assert_eq!(body, "local control");
            } else {
                let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body["code"], code);
            }
        }
    }

    #[test]
    fn finite_agui_replay_matches_only_single_explicit_false_follow() {
        for (method, uri, expected) in [
            (
                Method::GET,
                "/api/v1/agui/events?thread_id=agt_one&follow=false",
                true,
            ),
            (
                Method::GET,
                "/api/v1/agui/events?thread_id=agt_one&starting_after=60&follow=false",
                true,
            ),
            (Method::GET, "/api/v1/agui/events?thread_id=agt_one", false),
            (
                Method::GET,
                "/api/v1/agui/events?thread_id=agt_one&follow=true",
                false,
            ),
            (
                Method::GET,
                "/api/v1/agui/events?thread_id=agt_one&follow=false&follow=true",
                false,
            ),
            (
                Method::GET,
                "/api/v1/agui/events?thread_id=agt_one&follow=false&follow=false",
                false,
            ),
            (
                Method::GET,
                "/api/v2/agents/agt_one/events?follow=false",
                false,
            ),
            (
                Method::POST,
                "/api/v1/agui/events?thread_id=agt_one&follow=false",
                false,
            ),
        ] {
            let request = Request::builder()
                .method(method)
                .uri(uri)
                .body(Body::empty())
                .unwrap();
            assert_eq!(finite_agui_replay(&request), expected, "{uri}");
        }
    }
}
