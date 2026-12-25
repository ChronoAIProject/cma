//! Where the identity source delivers its signed account events. It is the
//! one caller of this route.
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    routing::post,
    Router,
};
use layer2_core::signed_delivery::DeliveryIntake;
use std::sync::Arc;

/// One event is a few hundred bytes.
pub const MAX_ACCOUNT_NOTICE_BYTES: usize = 16 * 1024;

type Intake = Arc<dyn DeliveryIntake>;

pub fn account_notices_router(intake: Intake) -> Router {
    Router::new()
        .route("/api/v1/identity-events", post(deliver))
        .layer(DefaultBodyLimit::max(MAX_ACCOUNT_NOTICE_BYTES))
        .with_state(intake)
}

#[utoipa::path(post, path = "/api/v1/identity-events", tag = "identity",
    request_body(content = String, content_type = "application/json",
        description = "One signed event, read exactly as sent"),
    responses((status = 204, description = "Recorded, already recorded, or of a kind this service does not use"),
    (status = 400, description = "Signed, but not a readable event"),
    (status = 401, description = "Unsigned, signed by another key, or signed more than five minutes ago"),
    (status = 404, description = "This deployment takes no identity events"),
    (status = 413, description = "Event exceeds 16 KiB"),
    (status = 503, description = "Not recorded; send it again"))
)]
pub(crate) async fn deliver(
    State(intake): State<Intake>,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    super::answered(intake.as_ref(), &headers, &body, StatusCode::NO_CONTENT).await
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(deliver))]
struct AccountNoticesApi;
pub(super) fn document() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi;
    AccountNoticesApi::openapi()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{sent, Fixed};
    use super::*;
    use axum::{body::Body, http::Request};
    use layer2_core::signed_delivery::{DeliveryOutcome, SignedDelivery};

    const ROUTE: &str = "/api/v1/identity-events";

    #[tokio::test]
    async fn each_outcome_is_answered_with_its_bare_status() {
        for (outcome, status) in [
            (DeliveryOutcome::Accepted, 204),
            (DeliveryOutcome::Unauthentic, 401),
            (DeliveryOutcome::Malformed, 400),
            (DeliveryOutcome::Unavailable, 503),
        ] {
            let router = account_notices_router(Fixed::giving(outcome));
            let request = Request::post(ROUTE).body(Body::from("{}"));
            let answer = sent(router, request.unwrap()).await;
            assert_eq!(answer, (status, 0), "{outcome:?}");
        }
    }

    #[tokio::test]
    async fn the_intake_is_given_the_bytes_and_every_header_line_as_sent() {
        let intake = Fixed::giving(DeliveryOutcome::Accepted);
        // Not JSON, no content type: judging it is the intake's work.
        let body = " {\"event_id\" :\t\"e-1\"}\n";
        let request = Request::post(ROUTE)
            .header("X-NyxID-Timestamp", "1798099200")
            .header("x-nyxid-signature", "sha256=aa")
            .header("X-Nyxid-Signature", "sha256=bb")
            .header("x-nyxid-delivery-id", &b"caf\xe9"[..])
            .body(Body::from(body));
        let router = account_notices_router(intake.clone());
        assert_eq!(sent(router, request.unwrap()).await, (204, 0));

        let seen = intake.seen.lock().unwrap();
        let (headers, given) = &seen[0];
        assert_eq!(given, body.as_bytes());
        let delivery = SignedDelivery {
            headers,
            body: given,
        };
        // Names arrive in lower case. One sent twice is not one header,
        // and a value that is not text does not come through as sent.
        assert_eq!(delivery.header("x-nyxid-timestamp"), Some("1798099200"));
        assert_eq!(delivery.header("x-nyxid-signature"), None);
        let signatures = headers
            .iter()
            .filter(|(name, _)| name == "x-nyxid-signature");
        assert_eq!(signatures.count(), 2);
        assert_eq!(delivery.header("x-nyxid-delivery-id"), Some("caf\u{fffd}"));
    }

    #[tokio::test]
    async fn an_oversized_event_is_refused_before_anything_judges_it() {
        let intake = Fixed::giving(DeliveryOutcome::Accepted);
        let router = || account_notices_router(intake.clone());
        let fits = Body::from(vec![b'x'; MAX_ACCOUNT_NOTICE_BYTES]);
        let request = Request::post(ROUTE).body(fits);
        assert_eq!(sent(router(), request.unwrap()).await.0, 204);
        let over = Body::from(vec![b'x'; MAX_ACCOUNT_NOTICE_BYTES + 1]);
        let request = Request::post(ROUTE).body(over);
        assert_eq!(sent(router(), request.unwrap()).await.0, 413);
        assert_eq!(intake.seen.lock().unwrap().len(), 1);

        // Only a POST to this one path is a delivery.
        let request = Request::get(ROUTE).body(Body::empty());
        assert_eq!(sent(router(), request.unwrap()).await.0, 405);
        let request = Request::post("/api/v1/identity-events/more").body(Body::empty());
        assert_eq!(sent(router(), request.unwrap()).await.0, 404);
        assert_eq!(intake.seen.lock().unwrap().len(), 1);
    }
}
