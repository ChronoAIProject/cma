//! One observation per locally owned invocation, including cancellation and replay.
use super::{
    names,
    operations::{self, Operation},
    timing::{IngressTiming, MediaLabel},
};
use crate::providers::ResponsesEvent;
use std::{
    future::Future,
    sync::{Arc, Mutex},
};

tokio::task_local! {
    static CURRENT: Arc<Mutex<State>>;
}
struct State {
    operation: Option<Operation>,
    provider: String,
    timing: Option<IngressTiming>,
    media: MediaLabel,
    outcome: Option<&'static str>,
    start_error: Option<&'static str>,
    stage_error: Option<&'static str>,
    pending_terminal: Option<&'static str>,
    stream_lost: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            operation: None,
            provider: String::new(),
            timing: None,
            media: MediaLabel::None,
            outcome: None,
            start_error: None,
            stage_error: None,
            pending_terminal: None,
            stream_lost: false,
        }
    }
}
struct Guard(Arc<Mutex<State>>);
impl Guard {
    fn finalize(&self, returned: bool) {
        let taken = {
            let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
            state.operation.take().map(|operation| {
                let error = (returned || state.outcome.is_some())
                    .then_some(state.stage_error.or(state.start_error))
                    .flatten();
                let outcome = state.outcome.or(error).unwrap_or("cancelled");
                (operation, state.provider.clone(), outcome, error)
            })
        };
        if let Some((mut operation, provider, outcome, error)) = taken {
            operation.finish(outcome);
            if let Some(error) = error {
                operations::provider_error(&provider, error);
            }
            drop(operation);
            metrics::gauge!(names::TURNS_INFLIGHT).decrement(1.);
        }
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        self.finalize(false);
    }
}

pub(crate) async fn observe_execution<F: Future>(future: F) -> F::Output {
    let state = Arc::new(Mutex::new(State::default()));
    let guard = Guard(state.clone());
    let result = CURRENT.scope(state, future).await;
    guard.finalize(true);
    result
}
fn update<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    CURRENT
        .try_with(|state| f(&mut state.lock().unwrap_or_else(|error| error.into_inner())))
        .ok()
}
pub(crate) fn activate(provider: &str, timing: Option<IngressTiming>) {
    let activated = update(|state| {
        if state.operation.is_some() {
            return false;
        }
        state.provider = provider.into();
        state.timing = timing;
        state.operation = Some(Operation::new(
            names::TURN_DURATION,
            names::PROVIDER,
            provider,
        ));
        true
    })
    .unwrap_or(false);
    if activated {
        metrics::gauge!(names::TURNS_INFLIGHT).increment(1.);
    }
}
fn mark_media(media: MediaLabel) {
    let timing = update(|state| {
        state.media = state.media.max(media);
        state.timing.clone()
    })
    .flatten();
    if let Some(timing) = timing {
        timing.mark_media(media);
    }
}
pub(crate) fn mark_prepared() {
    mark_media(MediaLabel::Prepared);
}
pub(crate) fn mark_fenced() {
    mark_media(MediaLabel::Fenced);
}
pub(crate) fn apply_media(timing: &IngressTiming) {
    if let Some(media) = update(|state| state.media) {
        timing.mark_media(media);
    }
}
pub(crate) fn start_failure(kind: &'static str) {
    update(|state| state.start_error = Some(kind));
}
pub(crate) fn refused() {
    update(|state| state.outcome = Some("refused"));
}
pub(crate) fn replayed() {
    update(|state| state.outcome = Some("replayed"));
}
pub(crate) fn stage_failure(kind: &'static str) {
    update(|state| state.stage_error = Some(kind));
}
pub(crate) fn delivery_outcome(outcome: &crate::delivery::intents::DeliveryOutcome) {
    if !matches!(
        outcome,
        crate::delivery::intents::DeliveryOutcome::Confirmed { .. }
    ) {
        stage_failure("delivery_unavailable");
    }
}
pub(crate) fn terminal(event: &ResponsesEvent) {
    let kind = match event {
        ResponsesEvent::Completed { .. } => "completed",
        ResponsesEvent::Failed { .. } => "failed",
        ResponsesEvent::Incomplete { .. } => "incomplete",
        _ => return,
    };
    update(|state| state.pending_terminal = Some(kind));
}
pub(crate) fn acknowledge_terminal() {
    update(|state| {
        if let Some(kind) = state.pending_terminal.take() {
            if matches!(kind, "failed" | "incomplete") {
                state.stage_error = Some(kind);
            }
            state.outcome = Some(kind);
        }
    });
}
pub(crate) fn stream_failure() {
    update(|state| state.stream_lost = true);
}
pub(crate) fn reconnected() {
    update(|state| state.stream_lost = false);
}
pub(crate) fn exhausted() {
    update(|state| {
        if state.stream_lost {
            state.stage_error = Some("stream_lost");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn observability_poisoned_state_still_balances_the_guard_on_unwind() {
        use futures_util::FutureExt;
        let capture = super::super::observability_test_support::Capture::new();
        let result = capture
            .run(
                std::panic::AssertUnwindSafe(observe_execution(async {
                    activate("cma_codex", None);
                    update::<()>(|_| panic!("synthetic poisoned state"));
                }))
                .catch_unwind(),
            )
            .await;
        assert!(result.is_err());
        assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 0.);
        assert_eq!(
            capture.sample(
                "cmaeg_turn_duration_seconds_count",
                &[("provider", "cma_codex"), ("outcome", "cancelled")]
            ),
            1.
        );
    }
}
