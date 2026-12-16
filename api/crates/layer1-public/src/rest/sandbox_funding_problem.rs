use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::sandbox::financial_admission::FinancialAdmissionError;
use serde_json::json;

pub(super) const PRIVATE_NO_STORE: &str = "private, no-store";

pub(crate) fn from_admission(error: FinancialAdmissionError) -> Response {
    let code = error.code();
    match error {
        FinancialAdmissionError::Restricted {
            reason,
            account_ref,
            standing_revision,
            top_up_url,
        } => private_no_store(
            (
                StatusCode::PAYMENT_REQUIRED,
                Json(json!({"error": {
                    "type": "invalid_request_error",
                    "code": code,
                    "message": "Sandbox funding restricts this action.",
                    "param": null,
                    "reason_code": reason.code(),
                    "retryable": false,
                    "account_ref": account_ref,
                    "standing_revision": standing_revision.to_string(),
                    "top_up_url": top_up_url.as_str()
                }})),
            )
                .into_response(),
        ),
        FinancialAdmissionError::Unavailable => unavailable(),
    }
}

pub fn unavailable() -> Response {
    let mut response = (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({"error": {
            "type": "server_error",
            "code": FinancialAdmissionError::Unavailable.code(),
            "message": "Sandbox funding is temporarily unavailable.",
            "param": null,
            "reason_code": "funding_unavailable",
            "retryable": true,
            "account_ref": null,
            "standing_revision": null,
            "top_up_url": null
        }})),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("5"));
    private_no_store(response)
}

pub(super) fn private_no_store(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(PRIVATE_NO_STORE),
    );
    response.headers_mut().remove(header::ETAG);
    response
}

#[cfg(test)]
mod tests {
    use axum::body::to_bytes;
    use layer2_core::sandbox::financial_admission::RestrictionReason;

    use super::*;

    #[tokio::test]
    async fn private_funding_response_strips_an_existing_etag() {
        let payload = json!({"enabled": true, "standing": {"standing_revision": "42"}});
        let supplied_etag = HeaderValue::from_static(r#""fixture-v1""#);
        let input = (
            StatusCode::OK,
            [
                (header::ETAG, supplied_etag.clone()),
                (
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("public, max-age=60"),
                ),
            ],
            Json(payload.clone()),
        )
            .into_response();
        assert_eq!(input.headers().get(header::ETAG), Some(&supplied_etag));

        let response = private_no_store(input);
        assert_eq!(response.status(), StatusCode::OK);
        assert!(!response.headers().contains_key(header::ETAG));
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
            payload
        );
    }

    #[tokio::test]
    async fn c5_spending_error_envelopes_preserve_refusal_and_retry_authority() {
        for (failure, status, expected, retry) in [
            (
                FinancialAdmissionError::Restricted {
                    reason: RestrictionReason::BufferExceeded,
                    account_ref: "fixture-account".into(),
                    standing_revision: 42,
                    top_up_url: url::Url::parse("https://identity.example/billing?action=topup")
                        .map(Box::new)
                        .unwrap(),
                },
                StatusCode::PAYMENT_REQUIRED,
                json!({"type":"invalid_request_error", "code":"sandbox_funding_restricted",
                    "message":"Sandbox funding restricts this action.", "param":null,
                    "reason_code":"buffer_exceeded", "retryable":false,
                    "account_ref":"fixture-account", "standing_revision":"42",
                    "top_up_url":"https://identity.example/billing?action=topup"}),
                None,
            ),
            (
                FinancialAdmissionError::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"type":"server_error", "code":"sandbox_funding_unavailable",
                    "message":"Sandbox funding is temporarily unavailable.", "param":null,
                    "reason_code":"funding_unavailable", "retryable":true,
                    "account_ref":null, "standing_revision":null, "top_up_url":null}),
                Some("5"),
            ),
        ] {
            let response = from_admission(failure);
            assert_eq!(response.status(), status);
            assert_eq!(
                response.headers()[header::CACHE_CONTROL],
                "private, no-store"
            );
            assert!(!response.headers().contains_key("x-cma-response-id"));
            assert_eq!(
                response
                    .headers()
                    .get(header::RETRY_AFTER)
                    .map(|value| value.to_str().unwrap()),
                retry
            );
            let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
                json!({"error":expected})
            );
        }
    }
}
