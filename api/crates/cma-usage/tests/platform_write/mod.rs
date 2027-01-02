use cma_usage::platform_write_coordination::PlatformWrites;
use std::time::Duration;

#[tokio::test]
async fn one_writer_at_a_time_and_a_cancelled_waiter_releases_its_turn() {
    let writes = PlatformWrites::default();
    let held = writes.lock().await;
    assert!(
        tokio::time::timeout(Duration::from_millis(10), writes.lock())
            .await
            .is_err()
    );
    drop(held);
    drop(
        tokio::time::timeout(Duration::from_secs(1), writes.lock())
            .await
            .expect("a released lock must admit the next writer"),
    );
}

#[test]
fn start_takes_the_platform_queue_even_when_sharded() {
    use cma_usage::platform_write_rules::{platform_turn_queues, PlatformTurnLog::*};

    assert!(platform_turn_queues(&[Other, Terminal, Started], true));
    assert!(platform_turn_queues(&[Terminal], false));
    assert!(!platform_turn_queues(&[Other, Terminal], true));
    assert!(!platform_turn_queues(&[Other], false));
    assert!(!platform_turn_queues(&[], true));
}

#[tokio::test]
async fn only_admission_waits_for_the_period_queue_when_sharded() {
    use cma_usage::platform_write_rules::{PlatformTurnLog, PlatformWriteRequest};

    let writes = PlatformWrites::default();
    let disabled = writes
        .lock_for(PlatformWriteRequest::Admission, true, || false)
        .await;
    assert!(disabled.is_none());

    let held = writes.lock().await;
    assert!(writes
        .lock_for(PlatformWriteRequest::Settlement, true, || panic!(
            "must skip hint"
        ))
        .await
        .is_none());
    assert!(writes
        .lock_for(
            PlatformWriteRequest::Conversation(&[PlatformTurnLog::Other]),
            false,
            || panic!("must skip hint")
        )
        .await
        .is_none());
    assert!(tokio::time::timeout(
        Duration::from_millis(10),
        writes.lock_for(PlatformWriteRequest::Admission, true, || true),
    )
    .await
    .is_err());
    assert!(tokio::time::timeout(
        Duration::from_millis(10),
        writes.lock_for(PlatformWriteRequest::Settlement, false, || true),
    )
    .await
    .is_err());
    drop(held);
    assert!(writes
        .lock_for(
            PlatformWriteRequest::Conversation(&[
                PlatformTurnLog::Terminal,
                PlatformTurnLog::Started
            ]),
            true,
            || true,
        )
        .await
        .is_some());
}
