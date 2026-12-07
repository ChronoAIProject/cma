use cmaeg_github::*;
use serde_json::json;

fn pending(count: usize) -> Vec<DispatchChannel> {
    (0..count)
        .map(|index| DispatchChannel {
            channel_id: format!("channel-{index}"),
            record_id: format!("record-{index}"),
            channel_version: 1,
            status: "pending".into(),
            reason: None,
            admission_id: None,
            attempts: 0,
            next_attempt_at: 100,
        })
        .collect()
}

fn sample_projection() -> GithubProjection {
    GithubProjection {
        delivery_id: "delivery-1".into(),
        event: "issues".into(),
        action: Some("opened".into()),
        installation_id: 99,
        repository: GithubRepository {
            id: 1001,
            full_name: "org/repo".into(),
        },
        number: 7,
        html_url: "https://github.com/org/repo/issues/7".into(),
        sender: GithubSender {
            login: "octocat".into(),
            r#type: Some("User".into()),
        },
        state: Some("open".into()),
        merged: None,
        draft: None,
    }
}

#[test]
fn every_channel_settles_across_multiple_bounded_batches() {
    let mut channels = pending(49);
    let mut admitted = Vec::new();
    for _ in 0..4 {
        let batch = dispatch_batch(&channels, 100);
        assert!(!batch.is_empty());
        assert!(batch.len() <= 16);
        for index in batch {
            channels[index].status = "dispatched".into();
            admitted.push(index);
        }
    }
    assert_eq!(admitted, (0..49).collect::<Vec<_>>());
    assert!(dispatch_batch(&channels, 100).is_empty());
}

#[test]
fn terminal_and_future_entries_leave_the_budget_for_due_work() {
    let mut channels = pending(65);
    for channel in &mut channels[..16] {
        channel.status = "dispatched".into();
    }
    for channel in &mut channels[16..32] {
        channel.status = "refused".into();
    }
    for channel in &mut channels[32..48] {
        channel.next_attempt_at = 101;
    }
    assert_eq!(dispatch_batch(&channels, 100), (48..64).collect::<Vec<_>>());
    channels[64].next_attempt_at = 99;
    assert_eq!(dispatch_batch(&channels, 99), vec![64]);
}

#[test]
fn repeated_failures_yield_to_older_due_work_after_reload() {
    let mut channels = pending(49);
    let mut attempted = vec![false; channels.len()];
    // Each tick arrives after every retry deadline: filtering alone is insufficient.
    for tick in 0..4 {
        let now = 100 + tick * 1000;
        let batch = dispatch_batch(&channels, now);
        assert_eq!(batch.len(), 16);
        for index in batch {
            attempted[index] = true;
            channels[index].attempts += 1;
            channels[index].next_attempt_at = now + 300;
        }
        channels = serde_json::from_slice(&serde_json::to_vec(&channels).unwrap()).unwrap();
    }
    assert!(attempted.into_iter().all(|attempted| attempted));
}

#[test]
fn dispatch_backoff_is_bounded() {
    assert_eq!(backoff(0), 5);
    assert_eq!(backoff(1), 10);
    assert_eq!(backoff(8), 1280);
    assert_eq!(backoff(99), 1280);
    assert_eq!(backoff(u32::MAX), 1280);
}

#[test]
fn dispatch_state_wire_format_preserves_exact_fields_defaults_and_unknown_rejection() {
    let state = DispatchState {
        schema_version: 1,
        projection: sample_projection(),
        channels: vec![DispatchChannel {
            channel_id: "ch_1".into(),
            record_id: "rec_1".into(),
            channel_version: 3,
            status: "pending".into(),
            reason: None,
            admission_id: None,
            attempts: 0,
            next_attempt_at: 1000,
        }],
        lease: Some(DispatchLease {
            owner: "worker-1".into(),
            until: 1030,
        }),
    };
    let encoded = serde_json::to_value(&state).unwrap();
    assert_eq!(
        encoded,
        json!({
            "schema_version": 1,
            "projection": {
                "delivery_id": "delivery-1",
                "event": "issues",
                "action": "opened",
                "installation_id": 99,
                "repository": {"id": 1001, "full_name": "org/repo"},
                "number": 7,
                "html_url": "https://github.com/org/repo/issues/7",
                "sender": {"login": "octocat", "type": "User"},
                "state": "open",
                "merged": null,
                "draft": null
            },
            "channels": [{
                "channel_id": "ch_1",
                "record_id": "rec_1",
                "channel_version": 3,
                "status": "pending",
                "reason": null,
                "admission_id": null,
                "attempts": 0,
                "next_attempt_at": 1000
            }],
            "lease": {"owner": "worker-1", "until": 1030}
        })
    );
    let decoded: DispatchState = serde_json::from_value(encoded.clone()).unwrap();
    assert_eq!(decoded, state);

    let minimal = json!({
        "schema_version": 1,
        "projection": encoded["projection"],
        "channels": [{
            "channel_id": "ch_1",
            "record_id": "rec_1",
            "channel_version": 3,
            "status": "pending"
        }]
    });
    let from_defaults: DispatchState = serde_json::from_value(minimal).unwrap();
    assert_eq!(from_defaults.lease, None);
    assert_eq!(from_defaults.channels[0].attempts, 0);
    assert_eq!(from_defaults.channels[0].next_attempt_at, 0);
    assert_eq!(from_defaults.channels[0].reason, None);
    assert_eq!(from_defaults.channels[0].admission_id, None);

    let mut bad_state = encoded.clone();
    bad_state["extra"] = json!(true);
    assert!(serde_json::from_value::<DispatchState>(bad_state).is_err());

    let mut bad_channel = encoded.clone();
    bad_channel["channels"][0]["extra"] = json!(true);
    assert!(serde_json::from_value::<DispatchState>(bad_channel).is_err());

    let mut bad_lease = encoded;
    bad_lease["lease"]["extra"] = json!(true);
    assert!(serde_json::from_value::<DispatchState>(bad_lease).is_err());
}

#[test]
fn dispatch_pending_and_receipt_status_and_authority_failures() {
    let mut channels = pending(3);
    channels[0].status = "dispatched".into();
    channels[1].status = "refused".into();
    let state = DispatchState {
        schema_version: 1,
        projection: sample_projection(),
        channels: channels.clone(),
        lease: None,
    };
    assert!(!has_pending_dispatch(None));
    assert!(has_pending_dispatch(Some(&state)));
    assert_eq!(receipt_status_for_dispatch(&channels, false), "pending");
    assert_eq!(receipt_status_for_dispatch(&channels, true), "accepted");

    apply_authority_failure_to_pending(&mut channels, 500, true);
    assert_eq!(channels[0].status, "dispatched");
    assert_eq!(channels[0].attempts, 0);
    assert_eq!(channels[1].status, "refused");
    assert_eq!(channels[1].attempts, 0);
    assert_eq!(channels[2].status, "pending");
    assert_eq!(channels[2].attempts, 1);
    assert_eq!(channels[2].next_attempt_at, 500 + backoff(1));
    assert_eq!(
        channels[2].reason.as_deref(),
        Some("github_authority_unavailable")
    );

    apply_authority_failure_to_pending(&mut channels, 600, false);
    assert_eq!(channels[2].status, "refused");
    assert_eq!(channels[2].attempts, 1);
    assert_eq!(channels[2].next_attempt_at, 500 + backoff(1));
    assert_eq!(
        channels[2].reason.as_deref(),
        Some("github_authority_tightened_before_admission")
    );
    assert_eq!(receipt_status_for_dispatch(&channels, false), "failed");
    assert_eq!(receipt_status_for_dispatch(&channels, true), "accepted");

    let terminal_state = DispatchState { channels, ..state };
    assert!(!has_pending_dispatch(Some(&terminal_state)));
}

#[test]
fn receipt_retention_and_delivery_pointers_match_storage_contract() {
    assert_eq!(receipt_retention_limit(Some("ignored")), 7 * 86400);
    assert_eq!(receipt_retention_limit(Some("pending")), 14 * 86400);
    assert_eq!(receipt_retention_limit(Some("accepted")), 14 * 86400);
    assert_eq!(receipt_retention_limit(None), 14 * 86400);

    let t = 1_700_000_000;
    assert!(is_receipt_retention_valid(
        t,
        t + 7 * 86400,
        t,
        Some("ignored")
    ));
    assert!(!is_receipt_retention_valid(
        t,
        t + 7 * 86400 + 1,
        t,
        Some("ignored")
    ));
    assert!(is_receipt_retention_valid(
        t,
        t + 14 * 86400,
        t,
        Some("pending")
    ));
    assert!(!is_receipt_retention_valid(
        t,
        t + 14 * 86400 + 1,
        t,
        Some("pending")
    ));
    assert!(!is_receipt_retention_valid(
        t,
        t + 86400,
        t + 86400,
        Some("pending")
    ));
    assert!(!is_receipt_retention_valid(t, t, t - 1, Some("pending")));

    let delivery = json!({
        "dispatch": {
            "channels": [
                {"status": "dispatched", "next_attempt_at": 10},
                {"status": "pending", "next_attempt_at": 250},
                {"status": "pending", "next_attempt_at": 120},
                {"status": "refused", "next_attempt_at": 5}
            ]
        }
    });
    assert!(delivery_pending(&delivery));
    assert_eq!(delivery_next_attempt(&delivery), Some(120));

    let settled = json!({
        "dispatch": {
            "channels": [
                {"status": "dispatched", "next_attempt_at": 10},
                {"status": "refused", "next_attempt_at": 5}
            ]
        }
    });
    assert!(!delivery_pending(&settled));
    assert_eq!(delivery_next_attempt(&settled), None);
    assert!(!delivery_pending(&json!({})));
    assert_eq!(delivery_next_attempt(&json!({})), None);
}

#[test]
fn task_status_projection_preserves_recovery_and_terminal_states() {
    use TaskConsumerState::*;
    assert_eq!(project_task_status([]), "queued");
    assert_eq!(project_task_status([Received]), "queued");
    assert_eq!(project_task_status([Queued]), "queued");
    assert_eq!(project_task_status([Dispatching]), "running");
    assert_eq!(project_task_status([Accepted]), "running");
    assert_eq!(project_task_status([Produced]), "running");
    assert_eq!(project_task_status([Unknown]), "recovering");
    assert_eq!(project_task_status([Completed]), "succeeded");
    assert_eq!(project_task_status([Completed, Completed]), "succeeded");
    assert_eq!(project_task_status([Completed, Queued]), "queued");
    assert_eq!(project_task_status([Completed, Accepted]), "running");
    assert_eq!(project_task_status([Refused]), "owner_action");
    assert_eq!(project_task_status([Completed, Failed]), "failed");
    assert_eq!(
        project_task_status([Failed, Unknown, Accepted, Completed]),
        "failed"
    );
    assert_eq!(
        project_task_status([Refused, Failed, Unknown, Accepted, Completed]),
        "owner_action"
    );
    assert_eq!(
        project_task_status([Unknown, Accepted, Completed]),
        "recovering"
    );
}
