//! Browser navigation evidence bridges an external click across sign-in.

use std::time::{SystemTime, UNIX_EPOCH};

use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Redirect, Response},
    Json,
};
use layer2_core::trigger_domain::{
    Placement, PlacementId, PublicTrigger, PublicTriggerId, TriggerAvailability,
};
use serde::Serialize;
use utoipa::ToSchema;

use super::TriggerAssetsState;

#[derive(Serialize, ToSchema)]
pub struct TriggerEntryIntentView {
    pub accepted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement_id: Option<String>,
}

#[utoipa::path(get, path = "/api/v1/triggers/public/{public_id}/open/{placement_id}", tag = "triggers", params(("public_id" = String, Path), ("placement_id" = String, Path)), responses((status = 303, description = "Return to the public Trigger page without starting a Launch"), (status = 404)), security(()))]
pub(super) async fn open(
    State(state): State<TriggerAssetsState>,
    Path((public_id, placement_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let deliberate =
        header_is(&headers, "sec-fetch-user", "?1") && navigation_headers(&headers, "document");
    redirect(&state, &public_id, &placement_id, deliberate).await
}

pub(super) fn navigation_headers(headers: &HeaderMap, destination: &str) -> bool {
    crate::entry_navigation(
        header_is(headers, "sec-fetch-mode", "navigate"),
        header_is(headers, "sec-fetch-dest", destination),
        headers.contains_key("purpose"),
        headers.contains_key("sec-purpose"),
    )
}

pub(super) async fn redirect(
    state: &TriggerAssetsState,
    public_id: &str,
    placement_id: &str,
    deliberate: bool,
) -> Response {
    let (mut response, value) = match navigation(state, public_id, placement_id).await {
        Ok((trigger, _)) => {
            let value = if crate::issue_entry_intent(
                deliberate,
                trigger.revision.content.consent.always_review,
            ) {
                format!("{}.{placement_id}", now_seconds())
            } else {
                String::new()
            };
            (
                Redirect::to(&format!("/t/{public_id}/{placement_id}")).into_response(),
                value,
            )
        }
        Err(status) => (status.into_response(), String::new()),
    };
    if crate::public_trigger_id(public_id.as_bytes()) {
        set_cookie(state, &mut response, public_id, &value);
    }
    private_headers(&mut response);
    response
}

pub(super) async fn navigation(
    state: &TriggerAssetsState,
    public_id: &str,
    placement_id: &str,
) -> Result<(PublicTrigger, Placement), StatusCode> {
    if !valid_ids(public_id, placement_id) {
        return Err(StatusCode::NOT_FOUND);
    }
    let trigger = state
        .triggers
        .trigger_by_public_id(&PublicTriggerId(public_id.to_owned()))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .filter(|trigger| trigger.availability == TriggerAvailability::Published)
        .ok_or(StatusCode::NOT_FOUND)?;
    if !matches!(state.standing.erasing(&trigger.owner).await, Ok(false)) {
        return Err(StatusCode::NOT_FOUND);
    }
    let placement = state
        .triggers
        .placement(
            &trigger.trigger_id,
            &trigger.owner,
            &PlacementId(placement_id.to_owned()),
        )
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .filter(|placement| placement.retired_at.is_none())
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok((trigger, placement))
}

#[utoipa::path(post, path = "/api/v1/triggers/public/{public_id}/entry-intent", tag = "triggers", params(("public_id" = String, Path)), responses((status = 200, body = TriggerEntryIntentView), (status = 403)), security(()))]
// formal: core — Read HeaderMap in request order and apply the first-cookie rule to decoded fields. | request_rules::first_named_entry_cookie
pub(super) async fn consume(
    State(state): State<TriggerAssetsState>,
    Path(public_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !crate::public_trigger_id(public_id.as_bytes()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let origin = state.public_origin().origin().ascii_serialization();
    if !crate::entry_origin(
        header_is(&headers, "origin", &origin),
        headers.get("sec-fetch-site").map(HeaderValue::as_bytes),
    ) {
        return StatusCode::FORBIDDEN.into_response();
    }
    // This timestamp/placement cookie records navigation only. Publisher
    // authority is checked by open and by launch admission, never by consuming it.
    let name = cookie_name(&state, &public_id);
    let placement_id = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .find_map(|field| crate::first_named_entry_cookie(field.as_bytes(), name.as_bytes()))
        .and_then(crate::entry_cookie_value)
        .and_then(|(timestamp, placement)| {
            let placement = crate::entry_cookie_placement(
                public_id.as_bytes(),
                timestamp,
                placement,
                now_seconds(),
            )?;
            std::str::from_utf8(placement).ok().map(str::to_owned)
        });
    let mut response = Json(TriggerEntryIntentView {
        accepted: placement_id.is_some(),
        placement_id,
    })
    .into_response();
    set_cookie(&state, &mut response, &public_id, "");
    private_headers(&mut response);
    response
}

fn valid_ids(public_id: &str, placement_id: &str) -> bool {
    crate::entry_ids(public_id.as_bytes(), placement_id.as_bytes())
}

pub(super) fn header_is(headers: &HeaderMap, name: &str, expected: &str) -> bool {
    let mut values = headers.get_all(name).iter();
    let first = values.next().map(HeaderValue::as_bytes);
    crate::single_header(first, values.next().is_some(), expected.as_bytes())
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn cookie_name(state: &TriggerAssetsState, public_id: &str) -> String {
    let (prefix, _, _) =
        crate::entry_cookie_attributes(state.public_origin().scheme() == "https", false);
    format!("{prefix}cma_entry_{public_id}")
}

fn set_cookie(state: &TriggerAssetsState, response: &mut Response, public_id: &str, value: &str) {
    let (_, secure, age) = crate::entry_cookie_attributes(
        state.public_origin().scheme() == "https",
        !value.is_empty(),
    );
    let cookie = format!(
        "{}={value}; Path=/; Max-Age={age}; HttpOnly; SameSite=Strict{secure}",
        cookie_name(state, public_id)
    );
    response.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie).expect("validated cookie fields"),
    );
}

pub(super) fn private_headers(response: &mut Response) {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
}

#[cfg(test)]
mod tests {
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;

    use super::*;
    use crate::rest::trigger_assets_test_support::{Fixture, ORIGIN, PLACEMENT_ID, PUBLIC_ID};

    #[tokio::test]
    async fn only_deliberate_document_navigation_carries_no_review_intent() {
        let fixture = Fixture::no_review();
        let uri = format!("/api/v1/triggers/public/{PUBLIC_ID}/open/{PLACEMENT_ID}");
        for deliberate in [false, true] {
            let mut request = Request::get(&uri);
            if deliberate {
                request = request
                    .header("sec-fetch-user", "?1")
                    .header("sec-fetch-mode", "navigate")
                    .header("sec-fetch-dest", "document");
            }
            let response = fixture
                .router()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::SEE_OTHER);
            assert_eq!(
                response.headers()[header::LOCATION],
                format!("/t/{PUBLIC_ID}/{PLACEMENT_ID}")
            );
            let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
            assert_eq!(cookie.contains("Max-Age=600"), deliberate);
            let intent = fixture
                .router()
                .oneshot(
                    Request::post(format!("/api/v1/triggers/public/{PUBLIC_ID}/entry-intent"))
                        .header(header::ORIGIN, ORIGIN)
                        .header("sec-fetch-site", "same-origin")
                        .header(header::COOKIE, cookie.split(';').next().unwrap())
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(intent.status(), StatusCode::OK);
            assert!(intent.headers()[header::SET_COOKIE]
                .to_str()
                .unwrap()
                .contains("Max-Age=0"));
            let body: serde_json::Value =
                serde_json::from_slice(&to_bytes(intent.into_body(), 2048).await.unwrap()).unwrap();
            assert_eq!(body["accepted"], deliberate);
        }
    }

    #[tokio::test]
    async fn review_scanners_and_cross_origin_consumption_do_not_authorize_start() {
        for (fixture, purpose) in [
            (Fixture::published(), None),
            (Fixture::no_review(), Some("prefetch")),
        ] {
            let mut request = Request::get(format!(
                "/api/v1/triggers/public/{PUBLIC_ID}/open/{PLACEMENT_ID}"
            ))
            .header("sec-fetch-user", "?1")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document");
            if let Some(purpose) = purpose {
                request = request.header("sec-purpose", purpose);
            }
            let response = fixture
                .router()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert!(response.headers()[header::SET_COOKIE]
                .to_str()
                .unwrap()
                .contains("Max-Age=0"));
        }
        let response = Fixture::no_review()
            .router()
            .oneshot(
                Request::post(format!("/api/v1/triggers/public/{PUBLIC_ID}/entry-intent"))
                    .header(header::ORIGIN, "https://elsewhere.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    #[tokio::test]
    async fn consuming_navigation_intent_preserves_cookie_headers_without_public_lookup() {
        let fixture = Fixture::no_review();
        let cookie = format!(
            "__Host-cma_entry_{PUBLIC_ID}={}.{PLACEMENT_ID}",
            now_seconds()
        );
        let response = fixture
            .router()
            .oneshot(
                Request::post(format!("/api/v1/triggers/public/{PUBLIC_ID}/entry-intent"))
                    .header(header::ORIGIN, ORIGIN)
                    .header("sec-fetch-site", "same-origin")
                    .header(header::COOKIE, cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
        assert!(response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0"));
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 2048).await.unwrap()).unwrap();
        assert_eq!(body["accepted"], true);
        assert_eq!(body["placement_id"], PLACEMENT_ID);
        assert_eq!(fixture.store.public_lookups(), 0);
    }
    #[tokio::test]
    async fn consuming_navigation_intent_uses_the_first_named_cookie() {
        let fixture = Fixture::no_review();
        let name = format!("__Host-cma_entry_{PUBLIC_ID}");
        let matching = format!("{name}={}.{PLACEMENT_ID}", now_seconds());

        for (first, expected) in [
            (
                HeaderValue::from_str(&format!("other=1; {name}=invalid")).unwrap(),
                None,
            ),
            (
                HeaderValue::from_bytes(format!("{name}=\u{80}").as_bytes()).unwrap(),
                Some(PLACEMENT_ID),
            ),
        ] {
            let response = fixture
                .router()
                .oneshot(
                    Request::post(format!("/api/v1/triggers/public/{PUBLIC_ID}/entry-intent"))
                        .header(header::ORIGIN, ORIGIN)
                        .header("sec-fetch-site", "same-origin")
                        .header(header::COOKIE, first)
                        .header(header::COOKIE, matching.as_str())
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body: serde_json::Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 2048).await.unwrap())
                    .unwrap();
            assert_eq!(body["accepted"], expected.is_some());
            assert_eq!(body["placement_id"].as_str(), expected);
        }
    }

    #[tokio::test]
    async fn opening_navigation_uses_existing_publisher_snapshot_without_extra_lookup() {
        use crate::rest::shared_stream_tests::ChangingStanding;
        for (fixture, deleting, public_id, placement_id, expected_status) in [
            (
                Fixture::no_review(),
                None,
                PUBLIC_ID,
                PLACEMENT_ID,
                StatusCode::SEE_OTHER,
            ),
            (
                Fixture::no_review(),
                Some("publisher"),
                PUBLIC_ID,
                PLACEMENT_ID,
                StatusCode::NOT_FOUND,
            ),
            (
                Fixture::no_review(),
                Some("outage"),
                PUBLIC_ID,
                PLACEMENT_ID,
                StatusCode::NOT_FOUND,
            ),
            (
                Fixture::no_review(),
                None,
                "pub_missing",
                PLACEMENT_ID,
                StatusCode::NOT_FOUND,
            ),
            (
                Fixture::retired_trigger(),
                None,
                PUBLIC_ID,
                PLACEMENT_ID,
                StatusCode::NOT_FOUND,
            ),
            (
                Fixture::no_review(),
                None,
                PUBLIC_ID,
                "plc_missing",
                StatusCode::NOT_FOUND,
            ),
            (
                Fixture::retired_placement(),
                None,
                PUBLIC_ID,
                PLACEMENT_ID,
                StatusCode::NOT_FOUND,
            ),
        ] {
            let standing = std::sync::Arc::new(ChangingStanding::default());
            *standing.0.lock().unwrap() = deleting;
            let state = super::super::TriggerAssetsState::new(fixture.store.clone(), ORIGIN)
                .unwrap()
                .with_account_standing(standing);
            let cookie_name = format!("__Host-cma_entry_{public_id}");
            let response = super::super::trigger_assets_router(state)
                .oneshot(
                    Request::get(format!(
                        "/api/v1/triggers/public/{public_id}/open/{placement_id}"
                    ))
                    .header("sec-fetch-user", "?1")
                    .header("sec-fetch-mode", "navigate")
                    .header("sec-fetch-dest", "document")
                    .header(
                        header::COOKIE,
                        format!("{cookie_name}={}.{PLACEMENT_ID}", now_seconds()),
                    )
                    .body(Body::empty())
                    .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                expected_status,
                "standing={deleting:?}, public_id={public_id}, placement_id={placement_id}"
            );
            assert_eq!(
                response.headers()[header::CACHE_CONTROL],
                "private, no-store"
            );
            assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
            let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
            if expected_status == StatusCode::SEE_OTHER {
                assert_eq!(
                    response.headers()[header::LOCATION],
                    format!("/t/{public_id}/{placement_id}")
                );
                assert!(cookie.starts_with(&format!("{cookie_name}=")));
                assert!(
                    cookie.ends_with("; Path=/; Max-Age=600; HttpOnly; SameSite=Strict; Secure")
                );
            } else {
                assert!(!response.headers().contains_key(header::LOCATION));
                assert_eq!(
                    cookie,
                    format!("{cookie_name}=; Path=/; Max-Age=0; HttpOnly; SameSite=Strict; Secure")
                );
            }
            assert_eq!(fixture.store.public_lookups(), 1);
        }
    }
}
