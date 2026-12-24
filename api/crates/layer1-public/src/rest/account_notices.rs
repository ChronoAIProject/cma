//! Where the identity source delivers its signed account events. It is the
//! one caller, it has no sign-in, and its signature is its only proof, so
//! the body reaches the intake exactly as it arrived and every answer is a
//! bare status. The source sends a delivery again until it gets a 2xx.
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    routing::post,
    Router,
};
use layer2_core::account_presence::{
    AccountNoticeDelivery, AccountNoticeIntake, AccountNoticeOutcome,
};
use std::sync::Arc;

/// One event is a few hundred bytes.
pub const MAX_ACCOUNT_NOTICE_BYTES: usize = 16 * 1024;

type Intake = Arc<dyn AccountNoticeIntake>;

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
    // Kept one entry per header line, so that a header sent twice is seen
    // twice. A value that is not text cannot match anything that was signed.
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(name, value)| {
            let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
            (name.as_str().to_owned(), value)
        })
        .collect();
    let delivery = AccountNoticeDelivery {
        headers: &headers,
        body: &body,
    };
    match intake.deliver(delivery).await {
        AccountNoticeOutcome::Accepted => StatusCode::NO_CONTENT,
        AccountNoticeOutcome::Unauthentic => StatusCode::UNAUTHORIZED,
        AccountNoticeOutcome::Malformed => StatusCode::BAD_REQUEST,
        AccountNoticeOutcome::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(deliver))]
struct AccountNoticesApi;
pub(super) fn document() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi;
    AccountNoticesApi::openapi()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use std::sync::Mutex;
    use tower::ServiceExt;

    type Delivered = (Vec<(String, String)>, Vec<u8>);

    /// Gives every delivery the same outcome and keeps what it was given.
    pub(crate) struct Fixed {
        outcome: AccountNoticeOutcome,
        seen: Mutex<Vec<Delivered>>,
    }

    impl Fixed {
        pub(crate) fn giving(outcome: AccountNoticeOutcome) -> Arc<Self> {
            let seen = Mutex::default();
            Arc::new(Self { outcome, seen })
        }
    }

    #[async_trait::async_trait]
    impl AccountNoticeIntake for Fixed {
        async fn deliver(&self, delivery: AccountNoticeDelivery<'_>) -> AccountNoticeOutcome {
            let given = (delivery.headers.to_vec(), delivery.body.to_vec());
            self.seen.lock().unwrap().push(given);
            self.outcome
        }
    }

    async fn sent(intake: Arc<Fixed>, request: Request<Body>) -> (u16, usize) {
        let response = account_notices_router(intake).oneshot(request).await;
        let response = response.unwrap();
        let status = response.status().as_u16();
        let body = axum::body::to_bytes(response.into_body(), 1024).await;
        (status, body.unwrap().len())
    }

    #[tokio::test]
    async fn each_outcome_is_answered_with_its_bare_status() {
        for (outcome, status) in [
            (AccountNoticeOutcome::Accepted, 204),
            (AccountNoticeOutcome::Unauthentic, 401),
            (AccountNoticeOutcome::Malformed, 400),
            (AccountNoticeOutcome::Unavailable, 503),
        ] {
            let request = Request::post("/api/v1/identity-events").body(Body::from("{}"));
            let answer = sent(Fixed::giving(outcome), request.unwrap()).await;
            assert_eq!(answer, (status, 0), "{outcome:?}");
        }
    }

    #[tokio::test]
    async fn the_intake_is_given_the_bytes_and_every_header_line_as_sent() {
        let intake = Fixed::giving(AccountNoticeOutcome::Accepted);
        // Not JSON, no content type: judging it is the intake's work.
        let body = " {\"event_id\" :\t\"e-1\"}\n";
        let request = Request::post("/api/v1/identity-events")
            .header("X-NyxID-Timestamp", "1798099200")
            .header("x-nyxid-signature", "sha256=aa")
            .header("X-Nyxid-Signature", "sha256=bb")
            .header("x-nyxid-delivery-id", &b"caf\xe9"[..])
            .body(Body::from(body));
        assert_eq!(sent(intake.clone(), request.unwrap()).await, (204, 0));

        let seen = intake.seen.lock().unwrap();
        let (headers, given) = &seen[0];
        assert_eq!(given, body.as_bytes());
        let delivery = AccountNoticeDelivery {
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
        let intake = Fixed::giving(AccountNoticeOutcome::Accepted);
        let fits = Body::from(vec![b'x'; MAX_ACCOUNT_NOTICE_BYTES]);
        let request = Request::post("/api/v1/identity-events").body(fits);
        assert_eq!(sent(intake.clone(), request.unwrap()).await.0, 204);
        let over = Body::from(vec![b'x'; MAX_ACCOUNT_NOTICE_BYTES + 1]);
        let request = Request::post("/api/v1/identity-events").body(over);
        assert_eq!(sent(intake.clone(), request.unwrap()).await.0, 413);
        assert_eq!(intake.seen.lock().unwrap().len(), 1);

        // Only a POST to this one path is a delivery.
        let request = Request::get("/api/v1/identity-events").body(Body::empty());
        assert_eq!(sent(intake.clone(), request.unwrap()).await.0, 405);
        let request = Request::post("/api/v1/identity-events/more").body(Body::empty());
        assert_eq!(sent(intake.clone(), request.unwrap()).await.0, 404);
        assert_eq!(intake.seen.lock().unwrap().len(), 1);
    }
}
