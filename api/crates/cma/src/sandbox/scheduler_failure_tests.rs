use std::io::Write;
use std::sync::Mutex;

use super::*;

const PRIVATE_DETAIL: &str = "synthetic private error detail";

struct FailingSweep {
    entered: Notify,
    release: Notify,
}

#[async_trait::async_trait]
impl SandboxSweep for FailingSweep {
    async fn run_due(&self, _now: SystemTime) -> Result<usize, SweepFailure> {
        self.entered.notify_one();
        self.release.notified().await;
        Err(SweepStoreError::new(
            Phase::Scan,
            Reason::Other,
            SandboxStoreError::Unavailable(PRIVATE_DETAIL.into()),
        )
        .failure)
    }
}

#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn scheduler_logs_only_fixed_sweep_failure_fields_in_run_and_drain() {
    let output = Output::default();
    let writer = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .json()
        .event_format(crate::diagnostic_format::json())
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    for during_drain in [false, true] {
        let probe = Arc::new(FailingSweep {
            entered: Notify::new(),
            release: Notify::new(),
        });
        let (shutdown, receiver) = watch::channel(false);
        let activity = crate::worker_supervision::Workers::new().get("sandboxes");
        let scheduler =
            SandboxScheduler::with_interval(Arc::clone(&probe), Duration::from_secs(10))
                .spawn_supervised(receiver, activity.clone());
        probe.entered.notified().await;

        if during_drain {
            shutdown.send(true).unwrap();
            settle_scheduler().await;
            assert_eq!(activity.snapshot().state, "draining");
        }
        probe.release.notify_one();
        if !during_drain {
            settle_scheduler().await;
            shutdown.send(true).unwrap();
        }
        scheduler.await.unwrap();
    }

    let logs = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    let failures: Vec<_> = logs
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|event| {
            event["fields"]["message"]
                .as_str()
                .is_some_and(|message| message.starts_with("sandbox lifecycle sweep failed"))
        })
        .collect();
    assert_eq!(failures.len(), 2);
    for (event, message) in failures.iter().zip([
        "sandbox lifecycle sweep failed",
        "sandbox lifecycle sweep failed during drain",
    ]) {
        assert_eq!(event["level"], "ERROR");
        assert_eq!(
            event["fields"],
            serde_json::json!({
                "message": message,
                "worker": "sandboxes",
                "phase": "scan",
                "reason": "other",
                "cause_class": "unavailable",
            })
        );
    }
    assert!(!logs.contains(PRIVATE_DETAIL));
}
