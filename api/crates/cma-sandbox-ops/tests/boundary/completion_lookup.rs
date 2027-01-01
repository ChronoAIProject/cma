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

#[tokio::test]
async fn successful_completion_observes_exact_durable_admission_before_releasing_its_permit() {
    use layer2_core::sandbox::{store::AgentCreateAdmission, AgentOrigin};
    use std::time::Duration;

    let slots = Arc::new(Semaphore::new(1));
    let mut agent = super::skill_cases::fixture_agent();
    agent.origin = AgentOrigin::Lifecycle {
        operation_id: "fixture-create".into(),
    };
    let expected_id = agent.id.clone();
    let timing = CompletionTiming {
        admission_ms: None,
        admitted_desktop: None,
        admitted_machine_included: None,
        ready_at: SystemTime::UNIX_EPOCH + Duration::from_millis(78),
        publish_ready_ms: 7,
        startup_phases: None,
    };
    let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
    let stream = captured.clone();
    struct Capture(Arc<std::sync::Mutex<Vec<u8>>>, Arc<Semaphore>);
    impl std::io::Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            assert_eq!(self.1.available_permits(), 0, "emission precedes release");
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let permits = slots.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_writer(move || Capture(stream.clone(), permits.clone()))
        .finish();
    let _subscription = tracing::subscriber::set_default(subscriber);
    schedule_completion_event(
        &slots,
        |received| {
            assert_eq!(received.id, expected_id);
            assert_eq!(slots.available_permits(), 0);
            future::ready(Ok(Some(AgentCreateAdmission {
                admitted_at_ms: 19,
                desktop: Some(false),
                machine_included: Some(true),
            })))
        },
        agent,
        "ordinary",
        "fixture runtime",
        timing,
    );
    let _released = tokio::time::timeout(Duration::from_secs(1), slots.acquire())
        .await
        .unwrap()
        .unwrap();
    let bytes = captured.lock().unwrap();
    let events: Vec<serde_json::Value> = std::str::from_utf8(&bytes)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|row: &serde_json::Value| row["fields"]["event"] == "agent_create_completed")
        .collect();
    assert_eq!(events.len(), 1);
    let event = &events[0]["fields"];
    assert_eq!(event["total_ms"], 59);
    assert_eq!(event["create_class"], "desktop");
    assert_eq!(event["publish_ready_ms"], 7);
    assert_eq!(event["runtime_path"], "fixture runtime");
    assert_eq!(event["ready_path"], "ordinary");
}

#[tokio::test(start_paused = true)]
async fn ready_lookup_keeps_the_first_publication_and_semaphore_gates() {
    use std::cell::Cell;

    use cma_sandbox_ops::agent_worker::ready_completion_lookup::schedule_startup_completion;
    use tokio::time::Instant;

    let mut agent = super::skill_cases::fixture_agent();
    let (sandbox, _) = super::runtime_authority_fixture();
    let slots = Arc::new(Semaphore::new(1));
    let held = slots.clone().try_acquire_owned().unwrap();
    let phases = Cell::new(0);
    let reads = Cell::new(0);
    let expected = agent.id.clone();
    let take_phases = |id: &layer2_core::AgentId| {
        assert_eq!(id, &expected);
        phases.set(phases.get() + 1);
        None
    };
    let read = |_| {
        reads.set(reads.get() + 1);
        future::ready(Ok(None))
    };

    agent.ready_at = None;
    schedule_startup_completion(&agent, &sandbox, Instant::now(), &slots, take_phases, read);
    assert_eq!(phases.get(), 1);
    assert_eq!(reads.get(), 0);
    assert_eq!(slots.available_permits(), 0);

    drop(held);
    agent.ready_at = Some("2026-09-05T00:00:00Z".into());
    schedule_startup_completion(&agent, &sandbox, Instant::now(), &slots, take_phases, read);
    assert_eq!(phases.get(), 1);
    assert_eq!(reads.get(), 0);
    assert_eq!(slots.available_permits(), 1);

    agent.ready_at = None;
    schedule_startup_completion(&agent, &sandbox, Instant::now(), &slots, take_phases, read);
    assert_eq!(phases.get(), 2);
    assert_eq!(reads.get(), 1);
    let permit = slots.acquire().await.unwrap();
    drop(permit);
    assert_eq!(slots.available_permits(), 1);
}
