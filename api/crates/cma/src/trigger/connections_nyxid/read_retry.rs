//! Integrated provider retry tests using the Auth service's production hint parser.

use std::time::Duration;

use reqwest::{Method, RequestBuilder, Response, StatusCode};
use tokio::time::Instant;

use super::{provider_retry_delay, ServiceConnectionError, PROVIDER_HTTP_TIMEOUT};

async fn send(request: RequestBuilder) -> Result<Response, ServiceConnectionError> {
    send_with_budget(request, PROVIDER_HTTP_TIMEOUT).await
}

async fn send_with_budget(
    request: RequestBuilder,
    budget: Duration,
) -> Result<Response, ServiceConnectionError> {
    cma_trigger::nyxid::read_retry::send_until(
        request,
        Instant::now() + budget,
        provider_retry_delay,
    )
    .await
}

mod tests;
