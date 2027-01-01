//! Attach the deployment-owned NyxID billing page to a typed credit refusal.

use axum::{
    extract::{Request, State},
    middleware::Next,
    response::Response,
};
use serde_json::{json, Value};
use url::Url;

tokio::task_local! {
    static BILLING_URL: Url;
}

/// Scope the configured billing page to the public request.
// formal: no decision — Forward the configured URL and the existing request future.
pub async fn with_billing_url(
    State(billing_url): State<Url>,
    request: Request,
    next: Next,
) -> Response {
    BILLING_URL.scope(billing_url, next.run(request)).await
}

/// Add the existing Sandbox funding recovery action to a credit refusal.
// formal: blocked — Attach the configured top-up action and URL to a credit refusal. | Task-local URL and JSON problem serialization | Read the request-local billing URL and attach both fields only when it is present. | rest::public_contract_tests::lifecycle_cases::restricted_agent_create_carries_the_configured_credit_recovery
pub fn add_to_problem(problem: &mut Value) {
    let _ = BILLING_URL.try_with(|url| {
        problem["recovery_actions"] = json!(["top_up"]);
        problem["top_up_url"] = json!(url.as_str());
    });
}
