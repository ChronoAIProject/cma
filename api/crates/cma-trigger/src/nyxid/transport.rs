//! Shared HTTP transport for NyxID connection evidence.

use std::time::Duration;

use reqwest::{header::HeaderMap, Client, RequestBuilder, Response};
use tokio::time::Instant;

use super::{read_retry, unavailable, ServiceConnectionError, PROVIDER_UNAVAILABLE};
use crate::rules::{nyxid_http_status, NyxidHttpStatus};

/// Borrow the configured client and owner-independent provider address.
pub struct NyxidTransport<'a> {
    pub(super) http: &'a Client,
    base_url: &'a str,
    retry_after: fn(&HeaderMap) -> Duration,
}

impl<'a> NyxidTransport<'a> {
    pub fn new(
        http: &'a Client,
        base_url: &'a str,
        retry_after: fn(&HeaderMap) -> Duration,
    ) -> Self {
        Self {
            http,
            base_url,
            retry_after,
        }
    }

    pub fn endpoint(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    pub async fn send(
        &self,
        request: RequestBuilder,
        missing_is_not_found: bool,
        deadline: Option<Instant>,
    ) -> Result<Response, ServiceConnectionError> {
        let response = match deadline {
            Some(deadline) => read_retry::send_until(request, deadline, self.retry_after).await?,
            None => request
                .send()
                .await
                .map_err(|_| unavailable(PROVIDER_UNAVAILABLE))?,
        };
        match nyxid_http_status(response.status().as_u16(), missing_is_not_found) {
            NyxidHttpStatus::Success => Ok(response),
            NyxidHttpStatus::NotFound => Err(ServiceConnectionError::NotFound),
            NyxidHttpStatus::Unavailable => Err(unavailable(PROVIDER_UNAVAILABLE)),
            NyxidHttpStatus::Refused => Err(ServiceConnectionError::Refused),
        }
    }
}
