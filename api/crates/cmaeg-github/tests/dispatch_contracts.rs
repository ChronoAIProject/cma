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
fn dispatch_pending_and_receipt_status_preserve_contract() {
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

    channels[2].status = "refused".into();
    assert_eq!(receipt_status_for_dispatch(&channels, false), "failed");
    assert_eq!(receipt_status_for_dispatch(&channels, true), "accepted");

    let terminal_state = DispatchState { channels, ..state };
    assert!(!has_pending_dispatch(Some(&terminal_state)));
}
