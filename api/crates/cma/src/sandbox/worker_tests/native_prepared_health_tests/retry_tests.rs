use super::*;
use layer3_adapter::agent_sandbox::NativeClaimGuardReason;
use tracing::instrument::WithSubscriber;
use tracing_subscriber::fmt::MakeWriter;

const PRIVATE_DETAIL: &str = "synthetic-provider-output-must-stay-redacted";

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl<'a> MakeWriter<'a> for Logs {
    type Writer = <Mutex<Vec<u8>> as MakeWriter<'a>>::Writer;

    fn make_writer(&'a self) -> Self::Writer {
        self.0.as_ref().make_writer()
    }
}

impl Logs {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

#[tokio::test(start_paused = true)]
async fn native_prepared_ready_retry_checks_both_stages_and_redacts_adapter_details() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let pools = pools(&harness, &[]);
    let prepared = ready(&harness, &pools, reservation(&harness).await).await;
    for (stage, expected_session_checks) in [("verify_runtime", 1), ("verify_session", 2)] {
        let (adapter, probe) = coherent(&harness, pools.clone(), Observation::Exact);
        let faults = if stage == "verify_runtime" {
            &probe.runtime_faults
        } else {
            &probe.session_faults
        };
        faults
            .lock()
            .unwrap()
            .push_back(ProbeFault::Fail(AdapterError::Unavailable(
                PRIVATE_DETAIL.into(),
            )));
        let logs = Logs::default();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(logs.clone())
            .finish();
        let start = tokio::time::Instant::now();
        let result = check(adapter.as_ref(), &prepared)
            .with_subscriber(subscriber)
            .await
            .unwrap();
        assert_eq!(result, prepared);
        assert_eq!(start.elapsed(), Duration::from_secs(5));
        assert_eq!(probe.inspections.load(Ordering::SeqCst), 2);
        assert_eq!(
            probe.session_checks.load(Ordering::SeqCst),
            expected_session_checks
        );
        assert_eq!(probe.reconnects.load(Ordering::SeqCst), 0);
        let logs = logs.text();
        let diagnostic = logs
            .lines()
            .find(|line| line.contains("native prepared Ready maintenance probe failed"))
            .expect("redacted probe warning");
        assert!(diagnostic.contains(&format!("stage=\"{stage}\"")));
        assert!(diagnostic.contains("error_category=\"unavailable\""));
        assert!(diagnostic.contains("attempt=1"));
        assert!(diagnostic.contains("retrying=true"));
        assert!(!logs.contains(PRIVATE_DETAIL));
    }
}

#[tokio::test(start_paused = true)]
async fn native_prepared_ready_retry_uses_one_deadline_for_runtime_and_session() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let pools = pools(&harness, &[]);
    let prepared = ready(&harness, &pools, reservation(&harness).await).await;
    let (adapter, probe) = coherent(&harness, pools, Observation::Exact);
    probe.runtime_faults.lock().unwrap().extend([
        ProbeFault::Fail(AdapterError::NativeClaimNotReady(
            NativeClaimGuardReason::TimedOut,
        )),
        ProbeFault::Delay(Duration::from_secs(6)),
    ]);
    probe
        .session_faults
        .lock()
        .unwrap()
        .push_back(ProbeFault::Delay(Duration::from_secs(5)));
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(logs.clone())
        .finish();
    let start = tokio::time::Instant::now();
    let result = check(adapter.as_ref(), &prepared)
        .with_subscriber(subscriber)
        .await;
    assert_eq!(start.elapsed(), Duration::from_secs(15));
    assert_eq!(probe.inspections.load(Ordering::SeqCst), 2);
    assert_eq!(probe.session_checks.load(Ordering::SeqCst), 1);
    assert_eq!(probe.reconnects.load(Ordering::SeqCst), 0);
    let logs = logs.text();
    assert!(logs.lines().any(|line| {
        line.contains("stage=\"verify_session\"")
            && line.contains("error_category=\"verification_timeout\"")
            && line.contains("attempt=2")
            && line.contains("retrying=false")
    }));
    let (next, _, delay) =
        crate::sandbox::native_prepared::complete_step(&prepared, None, result.map(|r| (r, None)));
    assert_eq!(next.state, WarmSandboxState::Retiring);
    assert_eq!(delay, 30);
}

#[tokio::test(start_paused = true)]
async fn native_prepared_ready_retry_retires_on_second_inconclusive_or_first_refusal() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let pools = pools(&harness, &[]);
    let prepared = ready(&harness, &pools, reservation(&harness).await).await;
    for (errors, expected_attempts) in [
        (
            vec![
                AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Pending),
                AdapterError::Unavailable(PRIVATE_DETAIL.into()),
            ],
            2,
        ),
        (
            vec![AdapterError::NativeClaimNotReady(
                NativeClaimGuardReason::CrashLoop,
            )],
            1,
        ),
        (vec![AdapterError::Rejected(PRIVATE_DETAIL.into())], 1),
        (vec![AdapterError::AccessRevoked], 1),
    ] {
        let expected = errors.last().unwrap().clone();
        let (adapter, probe) = coherent(&harness, pools.clone(), Observation::Exact);
        probe
            .runtime_faults
            .lock()
            .unwrap()
            .extend(errors.into_iter().map(ProbeFault::Fail));
        let start = tokio::time::Instant::now();
        let result = check(adapter.as_ref(), &prepared).await;
        assert_eq!(result.as_ref().unwrap_err(), &expected);
        assert_eq!(
            start.elapsed().as_secs(),
            (expected_attempts as u64 - 1) * 5
        );
        assert_eq!(probe.inspections.load(Ordering::SeqCst), expected_attempts);
        assert_eq!(probe.session_checks.load(Ordering::SeqCst), 0);
        assert_eq!(probe.reconnects.load(Ordering::SeqCst), 0);
        let (next, _, delay) = crate::sandbox::native_prepared::complete_step(
            &prepared,
            None,
            result.map(|r| (r, None)),
        );
        assert_eq!(next.state, WarmSandboxState::Retiring);
        assert_eq!(delay, 30);
    }
}
