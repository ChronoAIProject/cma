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
use crate::trigger_button_rules::{
    first_entry_cookie, trigger_consume_origin, trigger_cookie_attributes,
    trigger_entry_user_navigation, trigger_navigation_headers, trigger_navigation_ids,
    trigger_owner_standing, trigger_placement, trigger_published, HeaderObservation,
    NavigationHeaders, TriggerAvailabilityObservation,
};

#[derive(Serialize, ToSchema)]
pub struct TriggerEntryIntentView {
    pub accepted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement_id: Option<String>,
}

#[utoipa::path(get, path = "/api/v1/triggers/public/{public_id}/open/{placement_id}", tag = "triggers", params(("public_id" = String, Path), ("placement_id" = String, Path)), responses((status = 303, description = "Return to the public Trigger page without starting a Launch"), (status = 404)), security(()))]
// formal: core — Apply the exact document navigation and user activation to the existing redirect. | Axum and async redirect | trigger_button_rules::trigger_entry_user_navigation
pub(super) async fn open(
    State(state): State<TriggerAssetsState>,
    Path((public_id, placement_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let deliberate = trigger_entry_user_navigation(
        observe_header(&headers, "sec-fetch-user"),
        observe_navigation(&headers),
    );
    redirect(&state, &public_id, &placement_id, deliberate).await
}

// formal: no decision — Read the original fields and the presence of either speculative marker.
fn observe_navigation(headers: &HeaderMap) -> NavigationHeaders<'_> {
    NavigationHeaders {
        mode: observe_header(headers, "sec-fetch-mode"),
        destination: observe_header(headers, "sec-fetch-dest"),
        purpose: headers.contains_key("purpose"),
        speculative: headers.contains_key("sec-purpose"),
    }
}

// formal: core — Apply the exact navigation gate to the raw mode and destination fields. | HeaderMap | trigger_button_rules::trigger_navigation_headers
pub(super) fn navigation_headers(headers: &HeaderMap, destination: &str) -> bool {
    trigger_navigation_headers(observe_navigation(headers), destination.as_bytes())
}

// formal: core — Use the real navigation result, then apply the existing intent and cookie rules. | async navigation, SystemTime and HTTP cookies | request_rules::issue_entry_intent, request_rules::public_trigger_id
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

// formal: no decision — Copy each Trigger store availability tag into its corresponding rule input.
fn observe_availability(availability: TriggerAvailability) -> TriggerAvailabilityObservation {
    match availability {
        TriggerAvailability::Draft => TriggerAvailabilityObservation::Draft,
        TriggerAvailability::Published => TriggerAvailabilityObservation::Published,
        TriggerAvailability::Retired => TriggerAvailabilityObservation::Retired,
    }
}

// formal: core — Apply exact identifiers, availability, owner standing and retirement before returning the observed Trigger and placement. | async TriggerStore and AccountStanding | request_rules::entry_ids, trigger_button_rules::trigger_published, trigger_button_rules::trigger_owner_standing, trigger_button_rules::trigger_placement
pub(super) async fn navigation(
    state: &TriggerAssetsState,
    public_id: &str,
    placement_id: &str,
) -> Result<(PublicTrigger, Placement), StatusCode> {
    if !trigger_navigation_ids(public_id, placement_id) {
        return Err(StatusCode::NOT_FOUND);
    }
    let trigger = state
        .triggers
        .trigger_by_public_id(&PublicTriggerId(public_id.to_owned()))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .filter(|trigger| trigger_published(observe_availability(trigger.availability)))
        .ok_or(StatusCode::NOT_FOUND)?;
    if !trigger_owner_standing(state.standing.erasing(&trigger.owner).await) {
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
        .filter(|placement| trigger_placement(placement.retired_at.as_ref()))
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok((trigger, placement))
}

#[utoipa::path(post, path = "/api/v1/triggers/public/{public_id}/entry-intent", tag = "triggers", params(("public_id" = String, Path)), responses((status = 200, body = TriggerEntryIntentView), (status = 403)), security(()))]
// formal: core — Check the exact Origin and first site field, then select the first named cookie before checking its age and placement. | Axum, SystemTime and cookie field decoding | trigger_button_rules::trigger_consume_origin, trigger_button_rules::first_entry_cookie, request_rules::entry_intent_fresh
pub(super) async fn consume(
    State(state): State<TriggerAssetsState>,
    Path(public_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !crate::public_trigger_id(public_id.as_bytes()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let origin = state.public_origin().origin().ascii_serialization();
    if !trigger_consume_origin(
        observe_header(&headers, "origin"),
        origin.as_bytes(),
        headers.get("sec-fetch-site").map(HeaderValue::as_bytes),
    ) {
        return StatusCode::FORBIDDEN.into_response();
    }
    // This timestamp/placement cookie records navigation only. Publisher
    // authority is checked by open and by launch admission, never by consuming it.
    let name = cookie_name(&state, &public_id);
    let cookies = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .flat_map(|header| header.split(';'))
        .filter_map(|part| part.trim().split_once('='));
    let placement_id = first_entry_cookie(cookies, &name)
        .and_then(|value| crate::entry_cookie_value(value.as_bytes()))
        .and_then(|(timestamp, placement)| {
            let now = now_seconds();
            let timestamp = crate::parse_entry_timestamp(timestamp)?;
            let placement = std::str::from_utf8(placement).ok()?;
            (crate::entry_intent_fresh(now, timestamp)
                && trigger_navigation_ids(&public_id, placement))
            .then(|| placement.to_string())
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

// formal: no decision — Project the first original field and the presence of any second field.
pub(super) fn observe_header<'a>(headers: &'a HeaderMap, name: &str) -> HeaderObservation<'a> {
    let mut values = headers.get_all(name).iter();
    HeaderObservation {
        first: values.next().map(HeaderValue::as_bytes),
        repeated: values.next().is_some(),
    }
}

// formal: core — Compare the observed single field with the exact requested text. | HeaderMap | request_rules::single_header
pub(super) fn header_is(headers: &HeaderMap, name: &str, expected: &str) -> bool {
    let observed = observe_header(headers, name);
    crate::single_header(observed.first, observed.repeated, expected.as_bytes())
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

// formal: core — Format the verified scheme prefix and original public Trigger ID as the cookie name. | Url and String formatting | trigger_button_rules::trigger_cookie_attributes
fn cookie_name(state: &TriggerAssetsState, public_id: &str) -> String {
    let (prefix, _, _) = trigger_cookie_attributes(state.public_origin().scheme(), "");
    format!("{prefix}cma_entry_{public_id}")
}

// formal: core — Append the original cookie value and the verified scheme and lifetime attributes. | Url, String formatting and HTTP HeaderValue | trigger_button_rules::trigger_cookie_attributes
fn set_cookie(state: &TriggerAssetsState, response: &mut Response, public_id: &str, value: &str) {
    let (_, secure, age) = trigger_cookie_attributes(state.public_origin().scheme(), value);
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

#[cfg(test)]
#[tokio::test]
async fn malformed_first_named_intent_cookie_does_not_fall_back() {
    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use tower::ServiceExt;

    use super::trigger_assets_test_support::{Fixture, ORIGIN, PLACEMENT_ID, PUBLIC_ID};

    let fixture = Fixture::no_review();
    let name = format!("__Host-cma_entry_{PUBLIC_ID}");
    let valid = format!("{name}={}.{}", now_seconds(), PLACEMENT_ID);
    for (first, second, accepted) in [
        (format!("{name}=not-a-timestamp"), valid.clone(), false),
        (valid.clone(), format!("{name}=not-a-timestamp"), true),
        (String::from("unrelated=value"), valid, true),
    ] {
        let response = fixture
            .router()
            .oneshot(
                Request::post(format!("/api/v1/triggers/public/{PUBLIC_ID}/entry-intent"))
                    .header(header::ORIGIN, ORIGIN)
                    .header(header::COOKIE, first)
                    .header(header::COOKIE, second)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let value: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 2048).await.unwrap()).unwrap();
        assert_eq!(value["accepted"], accepted);
        assert_eq!(
            value["placement_id"].as_str(),
            accepted.then_some(PLACEMENT_ID)
        );
    }
}
