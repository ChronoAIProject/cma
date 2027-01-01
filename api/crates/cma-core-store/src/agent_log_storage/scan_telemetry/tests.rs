use super::*;

#[tokio::test]
async fn every_fixed_caller_counts_success_failure_and_cancellation() {
    let counters = Arc::new(Counters::default());
    for caller in CALLERS {
        {
            let mut scan = Scan::new(counters.clone(), caller);
            scan.document(127);
            scan.document(233);
            scan.started -= std::time::Duration::from_millis(1);
            scan.complete();
        }
        {
            let mut empty = Scan::new(counters.clone(), caller);
            empty.complete();
        }
        drop(Scan::new(counters.clone(), caller)); // pre-read refusal
        {
            let mut partial = Scan::new(counters.clone(), caller);
            partial.document(59); // consumed offending BSON on validation failure
        }
        let cancelled = async {
            let mut scan = Scan::new(counters.clone(), caller);
            scan.document(73);
            std::future::pending::<()>().await;
            scan.complete();
        };
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(1), cancelled)
                .await
                .is_err()
        );
        let success = counters.snapshot(caller, true);
        assert_eq!(&success[..3], &[2, 2, 360], "{caller:?}");
        assert!(success[3] >= 1_000);
        let failed = counters.snapshot(caller, false);
        assert_eq!(&failed[..3], &[3, 2, 132], "{caller:?}");
        assert!(failed[3] >= 1_000);
    }
}

#[test]
fn caller_and_step_inventory_is_closed_unique_and_exhaustive() {
    use layer2_core::sandbox::lifecycle::MajorOpKind;

    let names: std::collections::HashSet<_> = CALLERS.iter().map(|c| c.name()).collect();
    assert_eq!(
        names,
        std::collections::HashSet::from([
            "worker_publication",
            "capacity_settlement",
            "runtime_reconciliation",
            "recovery_proof",
            "inactivity_proof",
            "title_discovery",
            "public_window_prefix",
            "conversation_publication",
            "checkpoint",
            "command_admission",
            "command_reconciliation",
            "unknown_commit_proof",
            "other",
        ])
    );
    let mut pairs = std::collections::HashSet::new();
    for (index, caller) in CALLERS.into_iter().enumerate() {
        assert_eq!(caller.index(), index);
        assert!(pairs.insert((caller.name(), caller.worker_step())));
        match caller {
            ScanCaller::WorkerPublication(kind) | ScanCaller::CapacitySettlement(kind) => {
                let expected = match kind {
                    MajorOpKind::StartAgent => "start_agent",
                    MajorOpKind::Turn => "turn",
                    MajorOpKind::StopAgent => "stop_agent",
                    MajorOpKind::RestartAgent => "restart_agent",
                    MajorOpKind::DeleteAgent => "delete_agent",
                    _ => panic!("unexpected operation kind in Agent scan inventory: {kind:?}"),
                };
                assert_eq!(caller.worker_step(), expected);
            }
            _ => assert_eq!(caller.worker_step(), "not_applicable"),
        }
    }
    let total = AtomicU64::new(u64::MAX - 1);
    add(&total, 9);
    assert_eq!(total.load(Ordering::Relaxed), u64::MAX);
}

#[derive(Clone, Default)]
struct Output(Arc<std::sync::Mutex<Vec<u8>>>);
impl std::io::Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Output {
    type Writer = Self;
    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

#[test]
fn emission_is_batched_numeric_and_cannot_inherit_private_span_fields() {
    let output = Output::default();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(output.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let span = tracing::info_span!(
        "private_request",
        agent_id = "private_agent_identity",
        error = "raw driver error and user content"
    );
    let _entered = span.enter();
    let counters = Arc::new(Counters::default());
    for caller in CALLERS {
        let mut scan = Scan::new(counters.clone(), caller);
        scan.document(123);
        scan.complete();
    }
    assert!(output.0.lock().unwrap().is_empty());
    counters.emit();
    let logs = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    assert_eq!(logs.lines().count(), 4 * CALLERS.len());
    for row in logs.lines() {
        assert!(
            row.contains("caller=")
                && row.contains("worker_step=")
                && row.contains("outcome=\"success\"")
        );
        assert!(
            !row.contains("private")
                && !row.contains("raw driver")
                && !row.contains("user content")
        );
    }
    assert!(logs.contains("cma_agent_log_scan_bytes_total") && logs.contains("value=123"));
    assert!(logs.contains("cma_agent_log_scan_duration_microseconds_total"));
    counters.emit();
    assert_eq!(output.0.lock().unwrap().len(), logs.len());
}

#[test]
fn scan_execution_export_is_once_per_attempt_including_failure() {
    for complete in [false, true] {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        metrics::with_local_recorder(&recorder, || {
            let mut scan = Scan::new(Arc::default(), ScanCaller::Other);
            for _ in 0..100 {
                scan.document(128);
            }
            if complete {
                scan.complete();
            }
            drop(scan);
        });
        let text = handle.render();
        for metric in [
            "cma_agent_log_scan_longest_section_seconds",
            "cma_agent_log_scan_driver_poll_seconds",
        ] {
            assert!(
                text.contains(&format!(r#"{metric}_count{{caller="other"}} 1"#)),
                "{text}"
            );
        }
        assert!(text.contains(r#"cma_agent_log_scan_yields_total{caller="other"} 0"#));
        for private in ["agent_id", "sandbox_id", "request_id", "user_id"] {
            assert!(!text.contains(private));
        }
    }
}
