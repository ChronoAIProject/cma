//! Integrated provider retry tests using the Auth service's production hint parser.

use std::time::Duration;

use reqwest::{Method, RequestBuilder, Response, StatusCode};
use tokio::time::Instant;

use cma_auth::auth::ProviderRetryAfter;
use cma_trigger::nyxid::read_retry::{send_until, PROVIDER_HTTP_TIMEOUT};
use layer2_core::trigger_domain::ServiceConnectionError;

async fn send(request: RequestBuilder) -> Result<Response, ServiceConnectionError> {
    send_with_budget(request, PROVIDER_HTTP_TIMEOUT).await
}

async fn send_with_budget(
    request: RequestBuilder,
    budget: Duration,
) -> Result<Response, ServiceConnectionError> {
    send_until(request, Instant::now() + budget, |headers| {
        ProviderRetryAfter::from_headers(headers).remaining()
    })
    .await
}

#[path = "nyxid_read_retry/tests.rs"]
mod tests;
