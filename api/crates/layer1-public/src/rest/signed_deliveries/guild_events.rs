//! Where Guild delivers the events of the workspaces this service's Agents
//! are shared with: one signed batch a request. Guild waits ten seconds
//! for the answer, takes any success as stored, and sends the same batch
//! again after anything else.
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    routing::post,
    Router,
};
use layer2_core::signed_delivery::DeliveryIntake;
use std::sync::Arc;

/// The most Guild puts in one batch.
pub const MAX_GUILD_EVENT_BATCH_BYTES: usize = 1024 * 1024;

type Intake = Arc<dyn DeliveryIntake>;

pub fn guild_events_router(intake: Intake) -> Router {
    Router::new()
        .route("/api/v1/guild/events", post(deliver_batch))
        .layer(DefaultBodyLimit::max(MAX_GUILD_EVENT_BATCH_BYTES))
        .with_state(intake)
}

#[utoipa::path(post, path = "/api/v1/guild/events", tag = "guild shares",
    request_body(content = String, content_type = "application/cloudevents-batch+json",
        description = "One signed batch of events, read exactly as sent"),
    responses((status = 202, description = "Stored, stored before, or nothing in it that this service acts on"),
    (status = 400, description = "A signature header is missing or repeated, the timestamp is not a whole number, or the body is not a batch"),
    (status = 401, description = "Signed by another key, or signed more than five minutes from now"),
    (status = 404, description = "This deployment takes no Guild events"),
    (status = 413, description = "Batch exceeds 1 MiB"),
    (status = 503, description = "Not stored; send it again"))
)]
pub(crate) async fn deliver_batch(
    State(intake): State<Intake>,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    super::answered(intake.as_ref(), &headers, &body, StatusCode::ACCEPTED).await
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(deliver_batch))]
struct GuildEventsApi;
pub(super) fn document() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi;
    GuildEventsApi::openapi()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{sent, Fixed};
    use super::*;
    use axum::{body::Body, http::Request};
    use layer2_core::signed_delivery::{DeliveryOutcome, SignedDelivery};

    const ROUTE: &str = "/api/v1/guild/events";

    #[tokio::test]
    async fn each_outcome_is_answered_with_its_bare_status() {
        for (outcome, status) in [
            (DeliveryOutcome::Accepted, 202),
            (DeliveryOutcome::Unauthentic, 401),
            (DeliveryOutcome::Malformed, 400),
            (DeliveryOutcome::Unavailable, 503),
        ] {
            let router = guild_events_router(Fixed::giving(outcome));
            // Labelled as Guild labels a batch.
            let request = Request::post(ROUTE)
                .header("content-type", "application/cloudevents-batch+json")
                .body(Body::from("[]"));
            let answer = sent(router, request.unwrap()).await;
            assert_eq!(answer, (status, 0), "{outcome:?}");
        }
    }

    #[tokio::test]
    async fn the_intake_is_given_the_bytes_and_every_header_line_as_sent() {
        let intake = Fixed::giving(DeliveryOutcome::Accepted);
        // Not JSON, no content type: judging it is the intake's work.
        let body = " [ {\"id\" :\t\"evt_1\"} ]\n";
        let request = Request::post(ROUTE)
            .header("Webhook-Id", "dlv_1")
            .header("webhook-timestamp", "1797940800")
            .header("webhook-signature", "v1,aa")
            .header("Webhook-Signature", "v1,bb")
            .body(Body::from(body));
        let router = guild_events_router(intake.clone());
        assert_eq!(sent(router, request.unwrap()).await, (202, 0));

        let seen = intake.seen.lock().unwrap();
        let (headers, given) = &seen[0];
        assert_eq!(given, body.as_bytes());
        let delivery = SignedDelivery {
            headers,
            body: given,
        };
        // Names arrive in lower case, and one sent twice is not one header.
        assert_eq!(delivery.header("webhook-id"), Some("dlv_1"));
        assert_eq!(delivery.header("webhook-timestamp"), Some("1797940800"));
        assert_eq!(delivery.header("webhook-signature"), None);
    }

    #[tokio::test]
    async fn an_oversized_batch_is_refused_before_anything_judges_it() {
        let intake = Fixed::giving(DeliveryOutcome::Accepted);
        let router = || guild_events_router(intake.clone());
        let fits = Body::from(vec![b' '; MAX_GUILD_EVENT_BATCH_BYTES]);
        let request = Request::post(ROUTE).body(fits);
        assert_eq!(sent(router(), request.unwrap()).await.0, 202);
        let over = Body::from(vec![b' '; MAX_GUILD_EVENT_BATCH_BYTES + 1]);
        let request = Request::post(ROUTE).body(over);
        assert_eq!(sent(router(), request.unwrap()).await.0, 413);
        assert_eq!(intake.seen.lock().unwrap().len(), 1);

        // Only a POST to this one path is a delivery.
        let request = Request::get(ROUTE).body(Body::empty());
        assert_eq!(sent(router(), request.unwrap()).await.0, 405);
        let request = Request::post("/api/v1/guild/events/more").body(Body::empty());
        assert_eq!(sent(router(), request.unwrap()).await.0, 404);
        let request = Request::post("/api/v1/guild").body(Body::empty());
        assert_eq!(sent(router(), request.unwrap()).await.0, 404);
        assert_eq!(intake.seen.lock().unwrap().len(), 1);
    }
}
