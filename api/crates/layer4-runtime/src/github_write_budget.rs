use std::time::Duration;

use axum::{
    body::{to_bytes, Body, Bytes},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse as _, Response},
};
use layer3_adapter::GithubCredentialRoute;
use tokio::time::Instant;

pub(super) const APPROVAL_WAIT: &str = "x-nyxid-approval-wait-seconds";
const DEFAULT_APPROVAL_SECONDS: u64 = 80;
const RESPONSE_MARGIN_SECONDS: u64 = 20;

#[derive(Clone, Copy, Debug)]
pub(in crate::upstream) struct WriteBudget {
    pub(super) deadline: Instant,
    pub(super) received_at: Instant,
    pub(super) approval_seconds: u64,
}

impl WriteBudget {
    pub(in crate::upstream) fn plan(
        headers: &HeaderMap,
        received_at: Instant,
    ) -> Result<Self, BudgetError> {
        let mut values = headers.get_all(APPROVAL_WAIT).iter();
        let approval_seconds = match values.next() {
            None => DEFAULT_APPROVAL_SECONDS,
            Some(value) => value
                .to_str()
                .ok()
                .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
                .and_then(|value| value.parse::<u64>().ok())
                .filter(|seconds| (10..=300).contains(seconds) && values.next().is_none())
                .ok_or(BudgetError::Invalid)?,
        };
        Ok(Self {
            approval_seconds,
            received_at,
            deadline: received_at + Duration::from_secs(approval_seconds + RESPONSE_MARGIN_SECONDS),
        })
    }

    fn dispatch_by(self) -> Instant {
        self.deadline - Duration::from_secs(self.approval_seconds)
    }

    pub(super) fn prepare(self, request: &mut reqwest::Request) -> Result<(), BudgetError> {
        let now = Instant::now();
        if now >= self.dispatch_by() {
            return Err(BudgetError::Exhausted);
        }
        request
            .headers_mut()
            .insert(APPROVAL_WAIT, HeaderValue::from(self.approval_seconds));
        *request.timeout_mut() = Some(self.deadline - now);
        Ok(())
    }

    pub(in crate::upstream) async fn read_body(
        budget: Option<Self>,
        body: Body,
        limit: usize,
        route: Option<&GithubCredentialRoute>,
        generation: Option<u64>,
    ) -> Result<Bytes, Response> {
        let read = to_bytes(body, limit);
        let bytes = match budget {
            // Preserve the requested NyxID approval window inside the absolute Runtime deadline.
            Some(budget) => tokio::time::timeout_at(budget.dispatch_by(), read)
                .await
                .map_err(|_| BudgetError::Exhausted.response(route, generation))?,
            None => read.await,
        };
        bytes.map_err(|_| {
            (
                StatusCode::PAYLOAD_TOO_LARGE,
                "proxy request body is too large",
            )
                .into_response()
        })
    }
}

#[derive(Debug)]
pub(in crate::upstream) enum BudgetError {
    Invalid,
    Exhausted,
}

impl BudgetError {
    pub(in crate::upstream) fn response(
        self,
        route: Option<&GithubCredentialRoute>,
        generation: Option<u64>,
    ) -> Response {
        let (status, code, message) = match self {
            Self::Invalid => (
                StatusCode::BAD_REQUEST,
                "github_proxy_invalid_approval_budget",
                "Provide at most one approval wait, between 10 and 300 seconds.",
            ),
            Self::Exhausted => (
                StatusCode::REQUEST_TIMEOUT,
                "github_proxy_write_budget_exhausted",
                "The request used too much of its write budget before dispatch.",
            ),
        };
        tracing::debug!(
            code,
            credential_generation = generation,
            outcome = "pre_dispatch_failure",
            "GitHub write budget refused"
        );
        super::failure(status, code, message, false, route, generation, None)
    }
}

#[cfg(test)]
#[path = "github_write_budget_tests.rs"]
mod tests;
