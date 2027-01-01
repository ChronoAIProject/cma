use cma_sandbox_domain::command_work::{CommandLease, CommandWorkState};
use serde_json::{from_value, json, to_value};

#[test]
fn stored_command_work_keeps_legacy_defaults() {
    let old_lease = json!({
        "claim": {
            "agent_id": "agt_fixture",
            "command_id": "cmd_fixture",
            "holder": "worker-fixture",
            "fence": 1,
        },
        "expires_at": "2026-12-30T09:00:05Z",
    });
    let old = json!({ "lease": old_lease, "dispatch": null, "failure": null });
    let work: CommandWorkState = from_value(old).unwrap();
    assert!(work.deferred_attempts.is_empty());
    assert_eq!(work.observation, None);
    assert_eq!(
        to_value(work).unwrap(),
        json!({
            "lease": old_lease,
            "dispatch": null,
            "failure": null,
            "observation": null,
        })
    );
}

#[test]
fn command_lease_expires_at_the_exact_stored_second() {
    let lease: CommandLease = from_value(json!({
        "claim": {
            "agent_id": "agt_fixture",
            "command_id": "cmd_fixture",
            "holder": "worker-fixture",
            "fence": 1,
        },
        "expires_at": "2026-12-30T09:00:05Z",
    }))
    .unwrap();
    assert!(lease.live_at("2026-12-30T09:00:04Z"));
    assert!(!lease.live_at("2026-12-30T09:00:05Z"));
    assert!(!lease.live_at("2026-12-30T09:00:06Z"));
    assert!(!lease.live_at("2026-12-30T09:00:04+00:00"));
}
