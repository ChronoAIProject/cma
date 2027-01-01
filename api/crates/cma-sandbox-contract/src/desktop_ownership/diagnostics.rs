//! Redacted observations for an owned desktop open. The attempt ID carries no authority.
use std::{cell::Cell, future::Future};

use http::HeaderMap;
use tokio::time::Instant;
use uuid::Uuid;

use super::rules::{desktop_post_state, desktop_refusal_response, DesktopPostState};
use crate::AdapterError;

pub use cma_runtime_wire::desktop_ownership::diagnostics::{from_headers, ATTEMPT_HEADER};

struct Attempt {
    id: Uuid,
    last_successful_stage: Cell<Option<&'static str>>,
}

tokio::task_local! { static ATTEMPT: Attempt; }

// formal: blocked — Retain the original attempt identity and stage across the supplied effect. | Tokio task-local | Restore the prior attempt after the effect. | desktop_ownership::diagnostics::tests::diagnostics_preserve_exact_challenge_observation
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

// formal: blocked — Read only the scoped original attempt. | Tokio task-local | Return the same attempt or absence. | desktop_ownership::diagnostics::tests::diagnostics_preserve_exact_challenge_observation
pub fn current() -> Option<Uuid> {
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

// formal: blocked — Scope the original receiver challenge observation to its future. | Tokio task-local and Drop | Restore the prior observation even on cancellation. | desktop_ownership::diagnostics::tests::diagnostics_preserve_exact_challenge_observation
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

// formal: blocked — Record the current monotonic start on the original scope. | Tokio task-local and Instant | Observe only the active challenge. | desktop_ownership::diagnostics::tests::diagnostics_preserve_exact_challenge_observation
pub fn challenge_post_started() {
    let _ = CHALLENGE_POST.try_with(|post| post.started.set(Some(Instant::now())));
}

// formal: blocked — Record the actual receipt and bounded diagnostics for the current challenge. | HTTP headers and Tokio time | Apply the checked 503 gate, keep the exact observed status and typed retry header. | desktop_ownership::diagnostics::tests::diagnostics_preserve_exact_challenge_observation
pub fn challenge_post_response(status: http::StatusCode, headers: &HeaderMap) {
    let _ = CHALLENGE_POST.try_with(|post| {
        post.response.set(Some(ChallengeResponse {
            received: Instant::now(),
            status: status.as_u16(),
            desktop_state: if desktop_refusal_response(status.as_u16()) {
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
    // formal: blocked — Emit the checked challenge receipt state and original elapsed observation. | Tokio Instant and tracing | Prefer a response over a send-only observation and preserve the native header fields. | desktop_ownership::diagnostics::tests::diagnostics_preserve_exact_challenge_observation
    fn drop(&mut self) {
        let response = self.response.get();
        let started = self.started.get();
        let post_state = match desktop_post_state(started.is_some(), response.is_some()) {
            DesktopPostState::Response => "response_received",
            DesktopPostState::Pending => "no_http_response",
            DesktopPostState::NotStarted => "not_started",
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

// formal: blocked — Project the original typed adapter refusal to a fixed diagnostic. | Sandbox Contract AdapterError | Preserve the exact closed diagnostic strings and the fallback. | desktop_ownership::diagnostics::tests::adapter_reasons_follow_the_original_variants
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

pub struct Stage {
    attempt_id: Option<Uuid>,
    stage: &'static str,
    started: Instant,
    finished: bool,
}

#[derive(Default)]
pub struct RuntimeRefusal {
    pub status: Option<u16>,
    pub code: Option<&'static str>,
    pub desktop_state: Option<&'static str>,
    pub retry_after_seconds: Option<u32>,
}

impl Stage {
    // formal: blocked — Capture current attempt identity and start instant. | Tokio task-local and Instant | Keep the original stage and unfinished flag. | desktop_ownership::diagnostics::tests::diagnostics_preserve_exact_challenge_observation
    pub fn new(stage: &'static str) -> Self {
        Self {
            attempt_id: current(),
            stage,
            started: Instant::now(),
            finished: false,
        }
    }

    // formal: blocked — Finish the original stage and retain the last success. | Tokio task-local | Record the exact stage if an attempt exists. | desktop_ownership::diagnostics::tests::diagnostics_preserve_exact_challenge_observation
    pub fn finish(&mut self) {
        self.finished = true;
        let _ = ATTEMPT.try_with(|attempt| attempt.last_successful_stage.set(Some(self.stage)));
    }

    // formal: blocked — Record exactly the original stage and refusal before finishing. | Tracing and Tokio task-local | Record the actual status and already bounded reason. | desktop_ownership::diagnostics::tests::diagnostics_preserve_exact_challenge_observation
    pub fn fail(&mut self, reason: &'static str, refusal: RuntimeRefusal) {
        self.record(reason, refusal);
        self.finished = true;
    }

    // formal: blocked — Emit a bounded observation only for the originally captured attempt. | Tracing and Tokio task-local | Preserve stage, previous success and elapsed fields. | desktop_ownership::diagnostics::tests::diagnostics_preserve_exact_challenge_observation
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
    // formal: blocked — Preserve the original unfinished-stage cancellation diagnostic. | Rust Drop and tracing | Finished stages never report cancellation. | desktop_ownership::diagnostics::tests::diagnostics_preserve_exact_challenge_observation
    fn drop(&mut self) {
        if !self.finished {
            self.record("cancelled", RuntimeRefusal::default());
        }
    }
}

// formal: blocked — Run the supplied effect and consume its exact success or refusal. | Original effect and tracing | Preserve the same result and only record the matching observation. | desktop_ownership::diagnostics::tests::diagnostics_preserve_exact_challenge_observation
pub async fn observe<T>(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn diagnostics_preserve_exact_challenge_observation() {
        let id = Uuid::from_u128(7);
        assert!(current().is_none());
        scope(id, async {
            assert_eq!(current(), Some(id));
            let mut headers = HeaderMap::new();
            headers.insert(
                super::super::wire::DESKTOP_STATE_HEADER,
                "starting".parse().unwrap(),
            );
            headers.insert(http::header::RETRY_AFTER, "17".parse().unwrap());
            scope_receiver_challenge(id, async {
                assert!(matches!(
                    desktop_post_state(false, false),
                    DesktopPostState::NotStarted
                ));
                challenge_post_started();
                assert!(CHALLENGE_POST.with(|post| post.started.get().is_some()));
                assert!(matches!(
                    desktop_post_state(true, false),
                    DesktopPostState::Pending
                ));
                for status in [
                    http::StatusCode::BAD_GATEWAY,
                    http::StatusCode::SERVICE_UNAVAILABLE,
                ] {
                    challenge_post_response(status, &headers);
                    let reply = CHALLENGE_POST.with(|post| post.response.get().unwrap());
                    assert_eq!(reply.status, status.as_u16());
                    assert_eq!(reply.retry_after_seconds, Some(17));
                    assert_eq!(
                        reply.desktop_state,
                        (status.as_u16() == 503).then_some("starting")
                    );
                    assert!(matches!(
                        desktop_post_state(true, true),
                        DesktopPostState::Response
                    ));
                }
            })
            .await;
            assert!(observe("ready", async { Ok(()) }).await.is_ok());
            assert_eq!(
                ATTEMPT.with(|attempt| attempt.last_successful_stage.get()),
                Some("ready")
            );
            assert_eq!(
                observe("refused", async {
                    Err::<(), _>(AdapterError::AccessRevoked)
                })
                .await,
                Err(AdapterError::AccessRevoked)
            );
        })
        .await;
        assert!(current().is_none());
    }

    #[test]
    fn adapter_reasons_follow_the_original_variants() {
        for (error, label) in [
            (AdapterError::DesktopStarting, "desktop_starting"),
            (AdapterError::DesktopFailed, "desktop_failed"),
            (
                AdapterError::Unavailable("private".into()),
                "adapter_unavailable",
            ),
            (AdapterError::Rejected("private".into()), "adapter_rejected"),
            (
                AdapterError::Unsupported("private".into()),
                "adapter_unsupported",
            ),
            (AdapterError::AccessRevoked, "access_revoked"),
            (
                AdapterError::AtCapacity("private".into()),
                "runtime_capacity",
            ),
            (
                AdapterError::TransactionCleanupCapacityExhausted,
                "adapter_error",
            ),
        ] {
            assert_eq!(adapter_reason(&error), label);
        }
    }
}
