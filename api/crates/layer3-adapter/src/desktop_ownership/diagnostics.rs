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
