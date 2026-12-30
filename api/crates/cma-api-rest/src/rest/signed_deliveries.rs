//! Where other services deliver what they sign. A sender has no sign-in
//! and its signature is its only proof, so the body reaches the intake
//! exactly as it arrived and every answer is a bare status. A sender sends
//! a delivery again until it is answered with a success.
use axum::http::{HeaderMap, StatusCode};
use layer2_core::signed_delivery::{DeliveryIntake, DeliveryOutcome, SignedDelivery};

mod account_notices;
mod guild_events;
pub use account_notices::{account_notices_router, MAX_ACCOUNT_NOTICE_BYTES};
pub use guild_events::{guild_events_router, MAX_GUILD_EVENT_BATCH_BYTES};

/// Hands one delivery to `intake` and answers with what became of it:
/// `accepted` when the sender need not send it again.
async fn answered(
    intake: &dyn DeliveryIntake,
    headers: &HeaderMap,
    body: &[u8],
    accepted: StatusCode,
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
    let delivery = SignedDelivery {
        headers: &headers,
        body,
    };
    match intake.deliver(delivery).await {
        DeliveryOutcome::Accepted => accepted,
        DeliveryOutcome::Unauthentic => StatusCode::UNAUTHORIZED,
        DeliveryOutcome::Malformed => StatusCode::BAD_REQUEST,
        DeliveryOutcome::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

pub(super) fn document() -> utoipa::openapi::OpenApi {
    let mut document = account_notices::document();
    document.merge(guild_events::document());
    document
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use axum::{body::Body, http::Request, Router};
    use std::sync::{Arc, Mutex};
    use tower::ServiceExt;

    type Delivered = (Vec<(String, String)>, Vec<u8>);

    /// Gives every delivery the same outcome and keeps what it was given.
    pub(crate) struct Fixed {
        outcome: DeliveryOutcome,
        pub(super) seen: Mutex<Vec<Delivered>>,
    }

    impl Fixed {
        pub(crate) fn giving(outcome: DeliveryOutcome) -> Arc<Self> {
            let seen = Mutex::default();
            Arc::new(Self { outcome, seen })
        }
    }

    #[async_trait::async_trait]
    impl DeliveryIntake for Fixed {
        async fn deliver(&self, delivery: SignedDelivery<'_>) -> DeliveryOutcome {
            let given = (delivery.headers.to_vec(), delivery.body.to_vec());
            self.seen.lock().unwrap().push(given);
            self.outcome
        }
    }

    /// The status of the answer and how many bytes its body has.
    pub(super) async fn sent(router: Router, request: Request<Body>) -> (u16, usize) {
        let response = router.oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let body = axum::body::to_bytes(response.into_body(), 1024).await;
        (status, body.unwrap().len())
    }
}
