use cma_sandbox_ops::operation_rules::scheduler_elapsed_ms;

#[test]
fn scheduler_elapsed_ms_rule() {
    assert_eq!(scheduler_elapsed_ms(0), 0);
    assert_eq!(scheduler_elapsed_ms(u64::MAX as u128), u64::MAX);
    assert_eq!(scheduler_elapsed_ms(u64::MAX as u128 + 2), 1);
}

#[test]
fn scheduler_diagnostics_emit_only_the_supplied_projection() {
    use cma_sandbox_ops::lifecycle_failure::{LifecycleAttempt, Phase};
    use cma_sandbox_ops::sandbox::agent_scheduler_diagnostics::*;
    use layer2_core::AgentId;
    use std::{
        io::Write,
        sync::{Arc, Mutex},
        time::Duration,
    };
    use tokio::time::Instant;
    use uuid::Uuid;

    #[derive(Clone, Default)]
    struct Recorded(Arc<Mutex<Vec<u8>>>);
    impl Write for Recorded {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let output = Recorded::default();
    let writer = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || writer.clone())
        .finish();
    let agent = AgentId("synthetic-private-agent-identity".into());
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent));
    let hint = Uuid::from_u128(7);
    tracing::subscriber::with_default(subscriber, || {
        let caller = tracing::error_span!("synthetic-caller", secret = "synthetic-caller-secret");
        let _span = caller.enter();
        failed(&attempt.terminated(true));
        discovered(
            &attempt,
            Duration::from_millis(8),
            Some(2),
            Some((hint, Duration::from_millis(4))),
        );
        slot_started(&attempt, Duration::from_millis(5), Some(hint));
        slot_released(&attempt, "done", "submitted", Some(hint));
        claim_retry_started(&attempt, hint, Instant::now());
    });
    let text = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    for field in [
        "agent lifecycle task failed",
        "discovery_ms=8",
        "rediscovery_wait_ms=4",
        "queue_ms=5",
        "outcome=",
        "failed_attempt_id=",
        "agent_hash=",
    ] {
        assert!(text.contains(field), "{text}");
    }
    assert!(!text.contains(agent.as_str()));
    assert!(!text.contains("synthetic-caller-secret"));
}
