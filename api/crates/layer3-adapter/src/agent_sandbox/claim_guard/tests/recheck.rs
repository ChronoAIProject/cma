use super::*;

#[tokio::test(start_paused = true)]
async fn initial_home_recheck_only_expedites_a_starting_runtime() {
    for (phase, deleting, terminated, reason) in [
        ("Failed", false, true, NativeClaimGuardReason::Inactive),
        ("Succeeded", false, true, NativeClaimGuardReason::Inactive),
        ("Running", true, false, NativeClaimGuardReason::Inactive),
        ("Running", false, true, NativeClaimGuardReason::Inactive),
        ("Pending", false, false, NativeClaimGuardReason::Pending),
    ] {
        let (member, mut pod) = resources("pod-uid", 0, false, false);
        let status = pod.status.as_mut().unwrap();
        status.phase = Some(phase.into());
        status.container_statuses.as_mut().unwrap()[0].state = Some(
            serde_json::from_value(if terminated {
                json!({"terminated": {"exitCode": 0}})
            } else {
                json!({"waiting": {"reason": "ContainerCreating"}})
            })
            .unwrap(),
        );
        if deleting {
            pod.metadata.deletion_timestamp =
                Some(serde_json::from_value(json!("2026-11-29T12:00:00Z")).unwrap());
        }
        let reads = AtomicUsize::new(0);
        let start = Instant::now();
        let outcome = with_initial_native_home_readiness_recheck(
            Some(start + BUDGET + HOME_RECHECK_BUDGET),
            wait_home(|| async {
                if reads.fetch_add(1, Ordering::Relaxed) == 0 {
                    std::future::pending().await
                } else {
                    sample(&member, &pod)
                }
            }),
        )
        .await;
        assert_eq!(
            outcome.unwrap_err(),
            AdapterError::NativeClaimNotReady(reason)
        );
        assert_eq!(reads.load(Ordering::Relaxed), 2);
        assert_eq!(start.elapsed(), BUDGET);
    }
}
