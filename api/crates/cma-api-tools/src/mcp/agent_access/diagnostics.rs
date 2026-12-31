use super::*;

use crate::request_rules::availability_reason;

pub(super) use crate::request_rules::UnavailableReason;

// formal: no decision — Render the fixed unavailable response and store the supplied reason unchanged.
pub(super) fn unavailable(reason: UnavailableReason) -> Response {
    let mut response = http_error(
        StatusCode::SERVICE_UNAVAILABLE,
        "Agent access service is temporarily unavailable",
    );
    response.extensions_mut().insert(reason);
    response
}

// formal: core — HTTP extensions supply the optional reason to the rule. The planned label is logged with the UUID inserted in the response. | request_rules::availability_reason
pub(super) fn observe(response: &mut Response) {
    let observed = response.extensions_mut().remove::<UnavailableReason>();
    let Some(reason) = availability_reason(observed) else {
        return;
    };
    let request_id = uuid::Uuid::new_v4().to_string();
    response.headers_mut().insert(
        "x-request-id",
        HeaderValue::from_str(&request_id).expect("generated UUID is a valid header"),
    );
    let span =
        tracing::warn_span!(target: "cma::agent_access", parent: None, "agent_access_availability");
    let _entered = span.enter();
    tracing::warn!(
        target: "cma::agent_access",
        parent: None,
        reason,
        request_id,
        "Agent access request unavailable"
    );
}
