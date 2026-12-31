use cma_sandbox_ops::agent_worker::{
    attempt_timing::{elapsed_ms, AttemptTiming, ScheduleOutcome, ScheduledTiming},
    ledger_telemetry::observe,
    support::WorkerFailure,
};
use cma_sandbox_ops::lifecycle_failure::{LifecycleAttempt, Phase};
use layer2_core::sandbox::store::{AGENT_RUNTIME_LEDGER_HOLD, AGENT_RUNTIME_STARTUP_HOLD};
use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::{self, Instant};

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Log {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

impl Log {
    fn lines(&self) -> Vec<serde_json::Value> {
        let data = self.0.lock().unwrap();
        std::str::from_utf8(&data)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

#[tokio::test(start_paused = true)]
async fn attempt_and_scheduled_timing_keep_their_exact_totals() {
    let log = Log::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(log.clone())
        .without_time()
        .json()
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let attempt = LifecycleAttempt::new(Phase::Execution, None);
    let scheduled = ScheduledTiming::new();
    let mut timing = AttemptTiming::new();
    time::advance(Duration::from_millis(25)).await;
    let claim = timing.start_claim();
    time::advance(Duration::from_millis(5)).await;
    timing.claim_ms = Some(elapsed_ms(claim));
    let execution = Instant::now();
    time::advance(Duration::from_millis(20)).await;
    timing.execution_ms = Some(elapsed_ms(execution));
    timing.emit(&attempt, true);
    scheduled.emit(&attempt, Some(ScheduleOutcome::Completed));

    let lines = log.lines();
    assert_eq!(lines.len(), 2);
    let attempt = &lines[0]["fields"];
    assert_eq!(attempt["preclaim_ms"], 25);
    assert_eq!(attempt["claim_ms"], 5);
    assert!(attempt["capture_ms"].is_null());
    assert_eq!(attempt["hint_captured"], false);
    assert_eq!(attempt["execution_ms"], 20);
    assert_eq!(attempt["total_ms"], 50);
    assert_eq!(attempt["unmeasured_ms"], 0);
    assert_eq!(lines[1]["fields"]["scheduled_ms"], 50);
}

#[test]
fn counts_only_holds_with_unknown_occupancy_and_no_caller_payload() {
    let log = Log::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(log.clone())
        .without_time()
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let private = "private telemetry fixture";
    let span = tracing::info_span!("caller", sandbox_id = private);
    let _entered = span.enter();

    for code in ["agent_cleanup_unavailable", AGENT_RUNTIME_STARTUP_HOLD] {
        observe(&WorkerFailure::retryable(code, private));
    }
    assert!(log.0.lock().unwrap().is_empty());
    for _ in 0..2 {
        observe(&WorkerFailure::retryable(
            AGENT_RUNTIME_LEDGER_HOLD,
            private,
        ));
    }

    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[0].contains("failures_total=1 "), "{text}");
    assert!(lines[1].contains("failures_total=2 "), "{text}");
    for line in lines {
        assert!(
            line.contains("reason=\"runtime_ledger_capacity\""),
            "{line}"
        );
        assert!(line.contains("occupancy=\"unknown\""), "{line}");
        assert!(line.contains("occupancy_support=\"unknown\""), "{line}");
    }
    assert!(!text.contains(private));
    assert!(!text.contains("sandbox_id"));
}
