use cma_sandbox_ops::agent_worker::completion_lookup::schedule_completion_event;
use cma_sandbox_ops::agent_worker::completion_lookup_rules::*;
use cma_sandbox_ops::agent_worker::create_completion::CompletionTiming;
use std::{future, sync::Arc, time::SystemTime};
use tokio::sync::Semaphore;

#[test]
fn completion_lookup_outcomes_keep_read_and_timer_distinct() {
    assert_eq!(
        completion_lookup_result(Ok(Ok::<_, &str>(Some(7)))),
        CompletionLookup::Observed(Some(7))
    );
    assert_eq!(
        completion_lookup_result(Ok(Ok::<Option<u8>, &str>(None))),
        CompletionLookup::Observed(None)
    );
    assert_eq!(
        completion_lookup_result(Ok(Err::<u8, _>("store"))),
        CompletionLookup::StoreFailed
    );
    assert_eq!(
        completion_lookup_result::<u8, &str>(Err(())),
        CompletionLookup::TimedOut
    );
    assert_eq!(completion_timing_projection(None), (None, None, None));
    assert_eq!(
        completion_timing_projection(Some(CompletionAdmission {
            admitted_at_ms: -17,
            desktop: Some(false),
            machine_included: Some(true),
        })),
        (Some(-17), Some(false), Some(true))
    );
}

#[tokio::test(start_paused = true)]
async fn full_semaphore_emits_without_calling_the_lookup() {
    use std::io::{self, Write};
    use std::sync::Mutex;
    use std::time::Duration;

    #[derive(Clone)]
    struct Output(Arc<Mutex<Vec<u8>>>);
    impl Write for Output {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let bytes = Arc::new(Mutex::new(Vec::new()));
    let output = Output(bytes.clone());
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_writer(move || output.clone())
        .finish();
    let _subscription = tracing::subscriber::set_default(subscriber);
    let slots = Arc::new(Semaphore::new(1));
    let held = slots.clone().try_acquire_owned().unwrap();
    let timing = || CompletionTiming {
        admission_ms: None,
        admitted_desktop: None,
        admitted_machine_included: None,
        ready_at: SystemTime::UNIX_EPOCH,
        publish_ready_ms: 27,
        startup_phases: None,
    };
    let text = || String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
    schedule_completion_event(
        &slots,
        |_| -> future::Ready<_> {
            panic!("a saturated Ready callback must not construct the read")
        },
        super::skill_cases::fixture_agent(),
        "ordinary",
        "fixture runtime",
        timing(),
    );
    assert!(text().contains("admission_lookup_saturated"));
    assert_eq!(
        text()
            .matches("\"event\":\"agent_create_completed\"")
            .count(),
        1
    );
    drop(held);

    schedule_completion_event(
        &slots,
        |_| future::pending(),
        super::skill_cases::fixture_agent(),
        "ordinary",
        "fixture runtime",
        timing(),
    );
    assert_eq!(slots.available_permits(), 0);
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_millis(249)).await;
    assert_eq!(slots.available_permits(), 0);
    assert_eq!(
        text()
            .matches("\"event\":\"agent_create_completed\"")
            .count(),
        1
    );
    tokio::time::sleep(Duration::from_millis(1)).await;
    tokio::task::yield_now().await;
    assert_eq!(slots.available_permits(), 1);
    let recorded = text();
    assert_eq!(
        recorded
            .matches("\"event\":\"agent_create_completed\"")
            .count(),
        2
    );
    assert_eq!(recorded.matches("\"publish_ready_ms\":27").count(), 2);
}
