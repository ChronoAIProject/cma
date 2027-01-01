use super::*;
use serde_json::json;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

#[test]
fn scheduler_alias_preserves_first_seen_order_and_exact_edges() {
    let cases = [
        ("1 Insufficient cpu, 1 Insufficient cpu", &["cpu"][..]),
        (
            "Insufficient cpu, 2 Insufficient memory, 1 Insufficient memory",
            &["cpu", "memory"],
        ),
        (
            concat!(
                r#"0/5 nodes are available: 1 Insufficient memory, 1 persistentvolumeclaim "fixture-pvc" not found, "#,
                "1 Insufficient cpu, 2 Insufficient memory. preemption: exceeded quota: fixture"
            ),
            &["memory", "volume", "cpu"],
        ),
        (
            r#"persistentvolumeclaim "fixture-pvc" not found on fixture-node"#,
            &[],
        ),
    ];
    for (reason, expected) in cases {
        let input = reason.to_owned();
        let labels: Vec<&'static str> = scheduling_classes(&input);
        assert_eq!(labels.as_slice(), expected, "{reason}");
    }
}

#[path = "tests/recheck.rs"]
mod recheck;

async fn wait<F, Fut>(stage: &'static str, observe: F) -> Result<(DynamicObject, Pod, PodBinding)>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Sample>>,
{
    wait_with_recheck(stage, None, observe).await
}

fn observed(uid: &str, restarts: i32, ready: bool, crash: bool) -> Sample {
    let (member, pod) = resources(uid, restarts, ready, crash);
    sample(&member, &pod).unwrap()
}

fn resources(uid: &str, restarts: i32, ready: bool, crash: bool) -> (DynamicObject, Pod) {
    let member: DynamicObject = serde_json::from_value(json!({
        "apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox",
        "metadata":{"name":"member", "uid":"member-uid", "generation":2},
        "status":{"conditions":[{"type":"Ready", "status":"True", "observedGeneration":2}]}
    }))
    .unwrap();
    let pod: Pod = serde_json::from_value(json!({
        "metadata":{"name":"pod", "uid":uid},
        "status":{"phase":"Running", "podIP":"10.0.0.7",
            "conditions":[{"type":"Ready", "status":if ready {"True"} else {"False"}}],
            "containerStatuses":[{"name":"runtime", "image":"image", "imageID":"image-id",
                "ready":ready, "restartCount":restarts,
                "state":if crash {json!({"waiting":{"reason":"CrashLoopBackOff"}})} else {json!({"running":{}})}
            }]}
    })).unwrap();
    (member, pod)
}

#[test]
fn stale_member_generation_and_incomplete_pod_readiness_are_pending() {
    for change in [
        "generation",
        "container",
        "pod",
        "terminating",
        "missing_runtime",
    ] {
        let (mut member, mut pod) = resources("pod-uid", 0, true, false);
        match change {
            "generation" => member.metadata.generation = Some(3),
            "container" => {
                pod.status
                    .as_mut()
                    .unwrap()
                    .container_statuses
                    .as_mut()
                    .unwrap()[0]
                    .ready = false
            }
            "pod" => {
                pod.status.as_mut().unwrap().conditions.as_mut().unwrap()[0].status = "False".into()
            }
            "terminating" => {
                pod.metadata.deletion_timestamp =
                    Some(serde_json::from_value(json!("2026-11-13T12:00:00Z")).unwrap())
            }
            _ => pod.status.as_mut().unwrap().container_statuses = None,
        }
        let observed = sample(&member, &pod).unwrap();
        assert!(observed.binding.is_none(), "{change}");
        assert!(observed.waiting_failure.is_none(), "{change}");
    }
}

#[test]
fn stale_unschedulable_condition_does_not_override_current_pod_state() {
    let (member, mut pod) = resources("pod-uid", 0, false, false);
    pod.spec = Some(
        serde_json::from_value(json!({
            "containers": [{"name": "runtime", "image": "image"}],
            "nodeName": "test-node"
        }))
        .unwrap(),
    );
    let status = pod.status.as_mut().unwrap();
    status.phase = Some("Pending".into());
    status.conditions = Some(
        serde_json::from_value(json!([
            {"type": "PodScheduled", "status": "False", "reason": "Unschedulable"}
        ]))
        .unwrap(),
    );
    assert!(sample(&member, &pod).is_ok());
    pod.spec.as_mut().unwrap().node_name = None;
    pod.metadata.deletion_timestamp =
        Some(serde_json::from_value(json!("2026-11-26T12:00:00Z")).unwrap());
    assert!(sample(&member, &pod).is_ok());
}

#[test]
fn scheduler_diagnostics_report_only_unique_classes_for_the_pending_pod() {
    struct LogWriter(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for LogWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let (member, mut pod) = resources("fixture-pod-uid", 0, false, false);
    pod.spec = Some(serde_json::from_value(json!({"containers": []})).unwrap());
    pod.status.as_mut().unwrap().phase = Some("Pending".into());
    let output = Arc::new(Mutex::new(Vec::<u8>::new()));
    let sink = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || LogWriter(sink.clone()))
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let _span = tracing::warn_span!("claim", owner = "fixture-owner").entered();
        for message in [
            r#"0/6 nodes are available: 2 Insufficient cpu, 2 Insufficient memory, 1 persistentvolumeclaim "fixture-volume" not found, 1 node(s) had untolerated taint {fixture-key: fixture-value}, 1 node(s) didn't match Pod's node affinity/selector. preemption: 1 exceeded quota: fixture-preemption."#,
            "exceeded quota: fixture-quota, requested: requests.cpu=1",
            "node fixture-node reported an unrecognized condition",
        ] {
            pod.status.as_mut().unwrap().conditions = Some(
                serde_json::from_value(json!([{
                    "type": "PodScheduled", "status": "False", "reason": "Unschedulable",
                    "message": message
                }]))
                .unwrap(),
            );
            assert!(matches!(
                sample(&member, &pod),
                Err(AdapterError::NativeClaimNotReady(
                    NativeClaimGuardReason::Unschedulable
                ))
            ));
        }
    });
    let bytes = output.lock().unwrap();
    let log = std::str::from_utf8(&bytes).unwrap();
    for class in ["cpu", "memory", "placement", "volume", "quota"] {
        assert_eq!(
            log.matches(&format!("scheduler_class=\"{class}\"")).count(),
            1,
            "{log}"
        );
    }
    assert!(!log.contains("fixture-"), "{log}");
    assert!(!log.contains("requested:"), "{log}");
    assert_eq!(log.lines().count(), 5, "{log}");
}

#[tokio::test(start_paused = true)]
async fn healthy_and_pending_then_ready_keep_the_original_binding() {
    for pending in [false, true] {
        let samples = Mutex::new(VecDeque::from(if pending {
            vec![
                observed("pod-uid", 8, false, false),
                observed("pod-uid", 8, true, false),
            ]
        } else {
            vec![observed("pod-uid", 8, true, false)]
        }));
        let start = tokio::time::Instant::now();
        let (_, _, binding) = wait("bind", || async {
            Ok(samples.lock().unwrap().pop_front().unwrap())
        })
        .await
        .unwrap();
        assert_eq!(binding.sandbox_uid, "member-uid");
        assert_eq!(binding.pod_uid, "pod-uid");
        assert_eq!(start.elapsed(), if pending { POLL } else { Duration::ZERO });
    }
}

#[tokio::test(start_paused = true)]
async fn crash_loop_exits_immediately_and_rising_restarts_exit_on_next_sample() {
    for (samples, reason, elapsed) in [
        (
            vec![observed("pod-uid", 4, false, true)],
            NativeClaimGuardReason::CrashLoop,
            Duration::ZERO,
        ),
        (
            vec![
                observed("pod-uid", 4, false, false),
                observed("pod-uid", 5, true, false),
            ],
            NativeClaimGuardReason::Restarting,
            POLL,
        ),
    ] {
        let samples = Mutex::new(VecDeque::from(samples));
        let start = tokio::time::Instant::now();
        let error = wait("home", || async {
            Ok(samples.lock().unwrap().pop_front().unwrap())
        })
        .await
        .unwrap_err();
        assert_eq!(error, AdapterError::NativeClaimNotReady(reason));
        assert!(!error.is_runtime_loss());
        assert_eq!(error.clone().context("private detail"), error);
        assert_eq!(start.elapsed(), elapsed);
    }
}

#[tokio::test(start_paused = true)]
async fn replacement_pod_does_not_inherit_restart_history() {
    let samples = Mutex::new(VecDeque::from([
        observed("old-pod", 2, false, false),
        observed("new-pod", 9, true, false),
    ]));
    let (_, _, binding) = wait("bind", || async {
        Ok(samples.lock().unwrap().pop_front().unwrap())
    })
    .await
    .unwrap();
    assert_eq!(binding.pod_uid, "new-pod");
}

#[tokio::test(start_paused = true)]
async fn pending_readiness_and_stalled_api_read_are_bounded() {
    for stalled in [false, true] {
        let start = tokio::time::Instant::now();
        let error = wait("bind", || async {
            if stalled {
                std::future::pending::<Result<Sample>>().await
            } else {
                Ok(observed("pod-uid", 0, false, false))
            }
        })
        .await
        .unwrap_err();
        assert_eq!(
            error,
            AdapterError::NativeClaimNotReady(if stalled {
                NativeClaimGuardReason::TimedOut
            } else {
                NativeClaimGuardReason::Pending
            })
        );
        assert_eq!(start.elapsed(), BUDGET);
    }
}

#[tokio::test(start_paused = true)]
async fn initial_home_recheck_uses_one_fresh_observation_after_timeout() {
    let timed_out = AdapterError::NativeClaimNotReady(NativeClaimGuardReason::TimedOut);
    let pending = AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Pending);
    let timeout = HOME_RECHECK_BUDGET + BUDGET;
    for (recheck, expected, elapsed) in [
        (Some(Ok(observed("pod-uid", 3, true, false))), None, BUDGET),
        (
            Some(Ok(observed("pod-uid", 3, false, false))),
            Some(pending),
            BUDGET,
        ),
        (
            Some(Err(AdapterError::Unavailable("transport".into()))),
            Some(timed_out.clone()),
            BUDGET,
        ),
        (
            Some(Err(AdapterError::AtCapacity("throttled".into()))),
            Some(timed_out.clone()),
            BUDGET,
        ),
        (
            Some(Err(AdapterError::Rejected("Claim changed".into()))),
            Some(AdapterError::Rejected("Claim changed".into())),
            BUDGET,
        ),
        (None, Some(timed_out), timeout),
    ] {
        let reads = AtomicUsize::new(0);
        let recheck = Mutex::new(recheck);
        let start = Instant::now();
        let result = with_initial_native_home_readiness_recheck(
            Some(start + timeout + POLL),
            wait_home(|| {
                let read = reads.fetch_add(1, Ordering::Relaxed);
                let result = if read == 2 {
                    recheck.lock().unwrap().take()
                } else {
                    None
                };
                async move {
                    match (read, result) {
                        (0, _) => Ok(observed("pod-uid", 3, false, false)),
                        (_, Some(result)) => result,
                        _ => std::future::pending().await,
                    }
                }
            }),
        )
        .await;
        match expected {
            Some(error) => assert_eq!(result.unwrap_err(), error),
            None => assert_eq!(result.unwrap().pod_uid, "pod-uid"),
        }
        assert_eq!(reads.load(Ordering::Relaxed), 3);
        assert_eq!(start.elapsed(), elapsed);
    }
}

#[tokio::test(start_paused = true)]
async fn initial_home_recheck_preserves_restart_history_and_lease_deadline() {
    for (window, expected_reads, reason) in [
        (Duration::ZERO, 2, NativeClaimGuardReason::TimedOut),
        (POLL, 3, NativeClaimGuardReason::TimedOut),
        (POLL * 2, 3, NativeClaimGuardReason::Restarting),
    ] {
        let reads = AtomicUsize::new(0);
        let start = Instant::now();
        let error = with_initial_native_home_readiness_recheck(
            Some(start + BUDGET + window),
            wait_home(|| async {
                match reads.fetch_add(1, Ordering::Relaxed) {
                    0 => Ok(observed("pod-uid", 3, false, false)),
                    1 => std::future::pending().await,
                    _ => {
                        tokio::time::sleep(POLL).await;
                        Ok(observed("pod-uid", 4, true, false))
                    }
                }
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(error, AdapterError::NativeClaimNotReady(reason));
        assert_eq!(reads.load(Ordering::Relaxed), expected_reads);
        assert_eq!(start.elapsed(), BUDGET + window.min(POLL));
    }
}

#[tokio::test(start_paused = true)]
async fn prior_pending_cannot_expedite_a_stalled_or_unavailable_observation() {
    for prior_pending in [false, true] {
        for stalled in [false, true] {
            let reads = std::sync::atomic::AtomicUsize::new(0);
            let start = tokio::time::Instant::now();
            let error = wait("bind", || async {
                let read = reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if prior_pending && read == 0 {
                    return Ok(observed("pod-uid", 0, false, false));
                }
                if stalled {
                    std::future::pending::<Result<Sample>>().await
                } else {
                    Err(AdapterError::Unavailable("transport".into()))
                }
            })
            .await
            .unwrap_err();
            assert_eq!(
                error,
                AdapterError::NativeClaimNotReady(NativeClaimGuardReason::TimedOut)
            );
            assert_eq!(start.elapsed(), BUDGET);
            if prior_pending {
                assert!(reads.load(std::sync::atomic::Ordering::Relaxed) >= 2);
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn identity_and_api_refusals_are_not_retried_as_readiness() {
    for error in [
        AdapterError::Rejected("wrong owner".into()),
        AdapterError::AtCapacity("limit".into()),
    ] {
        let start = tokio::time::Instant::now();
        assert_eq!(
            wait("home", || async { Err(error.clone()) })
                .await
                .unwrap_err(),
            error
        );
        assert_eq!(start.elapsed(), Duration::ZERO);
    }
}

#[tokio::test(start_paused = true)]
async fn metrics_are_bounded_and_include_cancellation() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    wait("bind", || async {
        Ok(observed("private-pod", 0, true, false))
    })
    .await
    .unwrap();
    assert!(wait("home", || async {
        Ok(observed("private-pod", 3, false, true))
    })
    .await
    .is_err());
    assert!(wait("home", || async {
        Err(AdapterError::NativeClaimNotReady(
            NativeClaimGuardReason::Unschedulable,
        ))
    })
    .await
    .is_err());
    assert!(tokio::time::timeout(
        Duration::from_millis(1),
        wait("bind", std::future::pending::<Result<Sample>>)
    )
    .await
    .is_err());
    let rendered = handle.render();
    for outcome in ["ready", "crash_loop", "unschedulable", "cancelled"] {
        assert!(
            rendered
                .lines()
                .any(|line| line.starts_with("cma_native_claim_guard_total{")
                    && line.contains(&format!("outcome=\"{outcome}\""))
                    && line.ends_with(" 1")),
            "{rendered}"
        );
    }
    assert!(rendered.contains("cma_native_claim_guard_seconds_count"));
    assert!(!rendered.contains("private-pod"));
}

#[tokio::test(start_paused = true)]
async fn blocked_image_and_config_waiting_reasons_exit_immediately() {
    for reason in [
        "ImagePullBackOff",
        "ErrImagePull",
        "CreateContainerConfigError",
        "InvalidImageName",
    ] {
        let (member, mut pod) = resources("pod-uid", 0, false, false);
        pod.status
            .as_mut()
            .unwrap()
            .container_statuses
            .as_mut()
            .unwrap()[0]
            .state = Some(serde_json::from_value(json!({"waiting": {"reason": reason}})).unwrap());
        let observed = sample(&member, &pod).unwrap();
        let samples = Mutex::new(VecDeque::from([observed]));
        let start = tokio::time::Instant::now();
        let error = wait("bind", || async {
            Ok(samples.lock().unwrap().pop_front().unwrap())
        })
        .await
        .unwrap_err();
        assert_eq!(
            error,
            AdapterError::NativeClaimNotReady(NativeClaimGuardReason::ContainerBlocked),
            "{reason}"
        );
        assert_eq!(start.elapsed(), Duration::ZERO, "{reason}");

        // A terminating Pod does not report a startup waiting failure.
        pod.metadata.deletion_timestamp =
            Some(serde_json::from_value(json!("2026-11-26T12:00:00Z")).unwrap());
        assert!(sample(&member, &pod).unwrap().waiting_failure.is_none());
    }
}
