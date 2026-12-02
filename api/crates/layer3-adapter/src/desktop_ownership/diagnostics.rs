//! Redacted observations for an owned desktop open. The attempt ID carries no authority.
use std::{cell::Cell, future::Future};

use http::HeaderMap;
use tokio::time::Instant;
use uuid::Uuid;

use crate::AdapterError;

pub const ATTEMPT_HEADER: &str = "x-cma-desktop-attempt";

struct Attempt {
    id: Uuid,
    last_successful_stage: Cell<Option<&'static str>>,
}

tokio::task_local! { static ATTEMPT: Attempt; }

pub async fn scope<F: Future>(attempt_id: Uuid, operation: F) -> F::Output {
    ATTEMPT
        .scope(
            Attempt {
                id: attempt_id,
                last_successful_stage: Cell::new(None),
            },
            operation,
        )
        .await
}

pub(crate) fn current() -> Option<Uuid> {
    ATTEMPT.try_with(|attempt| attempt.id).ok()
}

struct ChallengePost {
    attempt_id: Uuid,
    started: Cell<Option<Instant>>,
    response: Cell<Option<ChallengeResponse>>,
}

#[derive(Clone, Copy)]
struct ChallengeResponse {
    received: Instant,
    status: u16,
    desktop_state: Option<&'static str>,
    retry_after_seconds: Option<u32>,
}

tokio::task_local! { static CHALLENGE_POST: ChallengePost; }

pub async fn scope_receiver_challenge<F: Future>(attempt_id: Uuid, operation: F) -> F::Output {
    CHALLENGE_POST
        .scope(
            ChallengePost {
                attempt_id,
                started: Cell::new(None),
                response: Cell::new(None),
            },
            operation,
        )
        .await
}

pub(crate) fn challenge_post_started() {
    let _ = CHALLENGE_POST.try_with(|post| post.started.set(Some(Instant::now())));
}

pub(crate) fn challenge_post_response(status: http::StatusCode, headers: &HeaderMap) {
    let _ = CHALLENGE_POST.try_with(|post| {
        post.response.set(Some(ChallengeResponse {
            received: Instant::now(),
            status: status.as_u16(),
            desktop_state: if status == http::StatusCode::SERVICE_UNAVAILABLE {
                super::wire::desktop_refusal_state(headers)
            } else {
                None
            },
            retry_after_seconds: headers
                .get(http::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok()?.parse().ok()),
        }));
    });
}

impl Drop for ChallengePost {
    fn drop(&mut self) {
        let response = self.response.get();
        let started = self.started.get();
        let post_state = match (started, response) {
            (_, Some(_)) => "response_received",
            (Some(_), None) => "no_http_response",
            (None, None) => "not_started",
        };
        tracing::info!(
            target: "cma::desktop::connect",
            parent: None,
            attempt_id = %self.attempt_id,
            post_state,
            post_elapsed_ms = started.map(|start| {
                let end = response.map_or_else(Instant::now, |value| value.received);
                (end - start).as_secs_f64() * 1000.0
            }),
            runtime_http_status = response.map(|value| value.status),
            desktop_state = response.and_then(|value| value.desktop_state),
            retry_after_seconds = response.and_then(|value| value.retry_after_seconds),
            "desktop receiver challenge POST completed"
        );
    }
}

pub fn from_headers(headers: &HeaderMap) -> Option<Uuid> {
    let mut values = headers.get_all(ATTEMPT_HEADER).iter();
    let value = values.next()?.to_str().ok()?;
    if value.len() != 36 || values.next().is_some() {
        return None;
    }
    let attempt = Uuid::parse_str(value).ok()?;
    (attempt.get_version_num() == 4).then_some(attempt)
}

pub fn adapter_reason(error: &AdapterError) -> &'static str {
    match error {
        AdapterError::DesktopStarting => "desktop_starting",
        AdapterError::DesktopFailed => "desktop_failed",
        AdapterError::Unavailable(_) => "adapter_unavailable",
        AdapterError::Rejected(_) => "adapter_rejected",
        AdapterError::Unsupported(_) => "adapter_unsupported",
        AdapterError::AccessRevoked => "access_revoked",
        AdapterError::AtCapacity(_) | AdapterError::RuntimeCapacity(_) => "runtime_capacity",
        _ => "adapter_error",
    }
}

pub(crate) struct Stage {
    attempt_id: Option<Uuid>,
    stage: &'static str,
    started: Instant,
    finished: bool,
}

#[derive(Default)]
pub(crate) struct RuntimeRefusal {
    pub status: Option<u16>,
    pub code: Option<&'static str>,
    pub desktop_state: Option<&'static str>,
    pub retry_after_seconds: Option<u32>,
}

impl Stage {
    pub(crate) fn new(stage: &'static str) -> Self {
        Self {
            attempt_id: current(),
            stage,
            started: Instant::now(),
            finished: false,
        }
    }

    pub(crate) fn finish(&mut self) {
        self.finished = true;
        let _ = ATTEMPT.try_with(|attempt| attempt.last_successful_stage.set(Some(self.stage)));
    }

    pub(crate) fn fail(&mut self, reason: &'static str, refusal: RuntimeRefusal) {
        self.record(reason, refusal);
        self.finished = true;
    }

    fn record(&self, reason: &'static str, refusal: RuntimeRefusal) {
        let Some(attempt_id) = self.attempt_id else {
            return;
        };
        tracing::info!(
            target: "cma::desktop::connect",
            parent: None,
            %attempt_id,
            failure_stage = self.stage,
            failure_reason = reason,
            last_successful_stage = ATTEMPT.try_with(|attempt| attempt.last_successful_stage.get()).ok().flatten(),
            elapsed_ms = self.started.elapsed().as_secs_f64() * 1000.0,
            runtime_http_status = refusal.status,
            runtime_error_code = refusal.code,
            desktop_state = refusal.desktop_state,
            retry_after_seconds = refusal.retry_after_seconds,
            "desktop adapter open failed"
        );
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !self.finished {
            self.record("cancelled", RuntimeRefusal::default());
        }
    }
}

pub(crate) async fn observe<T>(
    stage: &'static str,
    operation: impl Future<Output = crate::Result<T>>,
) -> crate::Result<T> {
    let mut stage = Stage::new(stage);
    let result = operation.await;
    match &result {
        Ok(_) => stage.finish(),
        Err(error) => stage.fail(adapter_reason(error), RuntimeRefusal::default()),
    }
    result
}
