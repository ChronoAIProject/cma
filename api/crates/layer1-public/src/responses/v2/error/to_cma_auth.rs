//! Definitions that move to `cma-auth`.

use super::*;

#[derive(Serialize, ToSchema)]
pub(in super::super) struct ResponsesV2ErrorEnvelope<'a> {
    pub(super) error: ResponsesV2Error<'a>,
}

#[derive(Serialize, ToSchema)]
pub(super) struct ResponsesV2Error<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) code: &'a str,
    pub(super) message: &'a str,
    #[schema(required = true)]
    pub(super) param: Option<&'a str>,
}

pub(in super::super) fn error(
    status: StatusCode,
    code: &str,
    message: &str,
    param: Option<&str>,
) -> Response {
    let kind = if status.is_server_error() {
        "server_error"
    } else {
        "invalid_request_error"
    };
    let mut response = (
        status,
        Json(ResponsesV2ErrorEnvelope {
            error: ResponsesV2Error {
                kind,
                code,
                message,
                param,
            },
        }),
    )
        .into_response();
    if matches!(
        status,
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
    ) {
        response
            .headers_mut()
            .insert("retry-after", "1".parse().unwrap());
    }
    response
}

pub fn unauthenticated() -> Response {
    error(
        StatusCode::UNAUTHORIZED,
        "authentication_required",
        "A current authenticated request credential is required.",
        None,
    )
}

pub(in super::super) fn unavailable() -> Response {
    error(StatusCode::SERVICE_UNAVAILABLE, "response_unavailable", "The response cannot be observed right now. Retry with the same idempotency key or retrieve the admitted response.", None)
}
