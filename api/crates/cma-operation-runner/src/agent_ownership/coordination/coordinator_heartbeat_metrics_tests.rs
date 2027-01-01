use super::*;
use crate::agent_ownership::coordination::MaintenanceStep;

#[tokio::test(start_paused = true)]
async fn legacy_heartbeat_observes_old_deadline_and_typed_results() {
    assert_heartbeat_observations(MaintenancePolicy::Legacy).await;
}

pub(in crate::agent_ownership::coordination::coordinator::renewal_tests) async fn assert_heartbeat_observations(
    policy: MaintenancePolicy,
) {
    for (mode, before_call, elapsed, outcome) in [
        (0, 3, 0, "confirmed"),
        (1, 3, 2, "timeout"),
        (7, 3, 0, "unavailable"),
        (8, 3, 0, "stale"),
        (9, 3, 0, "invalid"),
        (11, 3, 0, "cancelled"),
        (12, 14, 1, "stale"),
    ] {
        let fixture = Fixture::with_policy(0, policy).await;
        let old = *fixture.manager.member_deadline.lock().unwrap();
        tokio::time::advance(Duration::from_secs(before_call)).await;
        fixture.store.heartbeat_mode.store(mode, Ordering::SeqCst);
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let _recorder = metrics::set_default_local_recorder(&recorder);
        let (logs, _subscriber) = Output::capture();
        let mut call = Box::pin(fixture.manager.maintain_step());
        if elapsed > 0 {
            assert!(futures_util::poll!(&mut call).is_pending());
            tokio::time::advance(Duration::from_secs(elapsed)).await;
        }
        if mode == 11 {
            assert!(futures_util::poll!(&mut call).is_pending());
            drop(call);
        } else {
            let result = call.await;
            match mode {
                0 => assert!(matches!(result, Ok(MaintenanceStep::Confirmed { .. }))),
                1 | 7 => assert!(matches!(result, Ok(MaintenanceStep::RetryAt(_)))),
                8 | 12 => assert!(matches!(result, Err(OwnershipError::Stale))),
                _ => assert!(matches!(result, Err(OwnershipError::IncompatibleProtocol))),
            }
        }
        let deadline = *fixture.manager.member_deadline.lock().unwrap();
        if mode == 0 {
            assert!(deadline > old);
        } else if matches!(mode, 1 | 7 | 11) {
            assert_eq!(deadline, old);
        }
        let headroom = 15 - before_call - elapsed;
        assert_observation(
            &recorder.handle().render(),
            outcome,
            elapsed as f64,
            headroom as f64,
        );
        let captured = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        let mut events = captured
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|event| event["fields"]["message"] == "Membership heartbeat timing");
        let event = events.next().expect("one timing event per call");
        assert!(events.next().is_none());
        let fields = &event["fields"];
        assert_eq!(fields["outcome"], outcome);
        assert_eq!(
            fields["mode"],
            match policy {
                MaintenancePolicy::Legacy => "legacy",
                MaintenancePolicy::ContainFailures => "contained",
            }
        );
        assert!(fields["start_offset_ms"].is_u64());
        assert_eq!(fields["elapsed_ms"], elapsed * 1_000);
        assert_eq!(
            fields["old_remaining_at_start_ms"],
            (15 - before_call) * 1_000
        );
        assert_eq!(fields["old_remaining_at_decision_ms"], headroom * 1_000);
        if mode == 0 {
            assert_eq!(fields["new_remaining_ms"], 15_000);
        } else {
            assert!(fields.get("new_remaining_ms").is_none());
        }
    }
}

pub(in crate::agent_ownership::coordination::coordinator::renewal_tests) fn assert_observation(
    rendered: &str,
    outcome: &str,
    elapsed: f64,
    headroom: f64,
) {
    for (metric, duration) in [
        ("cma_am_membership_renewal_seconds", elapsed),
        ("cma_am_membership_headroom_seconds", headroom),
    ] {
        let prefix = format!("{metric}_count");
        let counts = rendered
            .lines()
            .filter(|line| line.starts_with(&prefix))
            .collect::<Vec<_>>();
        assert_eq!(
            counts,
            [format!(r#"{metric}_count{{outcome="{outcome}"}} 1"#)]
        );
        assert!(
            rendered.lines().any(|line| {
                line == format!(r#"{metric}_sum{{outcome="{outcome}"}} {duration}"#)
            }),
            "{rendered}"
        );
    }
}
