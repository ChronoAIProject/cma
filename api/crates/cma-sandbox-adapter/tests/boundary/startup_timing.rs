use cma_sandbox_adapter::startup_timing_policy::{startup_cancelled, startup_correlation_label, startup_outcome, StartupOutcome};

#[test]
fn startup_outcomes_keep_original_trace_labels() {
    assert_eq!(startup_outcome(Some(true)).label(), "ok");
    assert_eq!(startup_outcome(Some(false)).label(), "error");
    assert_eq!(startup_outcome(None).label(), "cancelled");
    assert_eq!(startup_cancelled(false), Some(StartupOutcome::Cancelled));
    assert_eq!(startup_cancelled(true), None);
    assert_eq!(startup_correlation_label(Some("digest")), "digest");
    assert_eq!(startup_correlation_label(None), "unknown");
}

#[tokio::test]
async fn startup_operation_keeps_the_original_digest_scope() {
    use cma_sandbox_adapter::startup_timing::{attachment_id, initialize_id, with_operation};
    use std::cell::Cell;
    use sha2::{Digest, Sha256};
    assert_eq!(initialize_id("namespace"), format!("{:x}", Sha256::digest(b"namespace")));
    let calls = Cell::new(0);
    let first = with_operation("identity", 17, async {
        attachment_id(|| {
            calls.set(calls.get() + 1);
            None
        })
    }).await;
    let second = with_operation("identity", 17, async { attachment_id(|| None) }).await;
    assert_eq!(calls.get(), 1);
    assert_eq!(first.len(), 36);
    assert_eq!(second.len(), 36);
    assert_ne!(first, second);
}

#[tokio::test]
async fn startup_timer_preserves_observed_result_and_cancellation() {
    use cma_sandbox_adapter::startup_timing::StartupTiming;
    use std::sync::{Arc, Mutex};
    use tracing::field::{Field, Visit};
    use tracing::instrument::WithSubscriber;
    use tracing_subscriber::{layer::Context, prelude::*, Layer};

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<String>>>);
    #[derive(Default)]
    struct Outcome(Option<String>);
    impl Visit for Outcome {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            if field.name() == "outcome" {
                self.0 = Some(format!("{value:?}"));
            }
        }
        fn record_str(&mut self, field: &Field, value: &str) {
            if field.name() == "outcome" {
                self.0 = Some(value.to_owned());
            }
        }
    }
    impl<S: tracing::Subscriber> Layer<S> for Capture {
        fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
            let mut outcome = Outcome::default();
            event.record(&mut outcome);
            if let Some(outcome) = outcome.0 {
                assert!(!event.is_contextual());
                assert!(event.parent().is_none());
                self.0.lock().unwrap().push(outcome);
            }
        }
    }
    let capture = Capture::default();
    async {
        let timer = StartupTiming::for_agent("original".to_owned(), || None);
        assert_eq!(timer.subphase("branch", "success", async { Ok::<_, &str>(17) }).await, Ok(17));
        assert_eq!(timer.subphase("branch", "error", async { Err::<(), _>("private") }).await, Err("private"));
        let mut pending = Box::pin(timer.subphase(
            "branch", "pending", std::future::pending::<Result<(), ()>>(),
        ));
        assert!(futures_util::poll!(pending.as_mut()).is_pending());
        drop(pending);
    }.with_subscriber(tracing_subscriber::registry().with(capture.clone())).await;
    assert_eq!(*capture.0.lock().unwrap(), ["ok", "error", "cancelled"]);
}
