use cma_sandbox_domain::command_ledger::{
    permits_claim, plan_lane_claim, replay_decision, ClaimIdentity, CommandClaim, LaneClaimPlan,
    ReplayDecision, ReplayIdentity,
};
use serde_json::{from_value, json, to_value};

#[test]
fn stored_command_claim_keeps_its_wire_fields() {
    let stored = json!({
        "agent_id": "agt_fixture",
        "command_id": "cmd_fixture",
        "holder": "worker-fixture",
        "fence": 9,
    });
    let claim: CommandClaim = from_value(stored.clone()).unwrap();
    assert_eq!(claim.agent_id.as_str(), "agt_fixture");
    assert_eq!(claim.command_id.as_str(), "cmd_fixture");
    assert_eq!(claim.holder, "worker-fixture");
    assert_eq!(claim.fence, 9);
    assert_eq!(to_value(claim).unwrap(), stored);

    let mut extra_field = stored;
    extra_field["unexpected"] = json!(true);
    assert!(from_value::<CommandClaim>(extra_field)
        .unwrap_err()
        .to_string()
        .starts_with("unknown field `unexpected`"));
}

#[test]
fn replay_respects_error_priority() {
    let replay = |scope, key, fingerprint, owner, continuation| {
        let requested = ReplayIdentity {
            scope: "scope",
            key: "key",
            fingerprint: "intent",
        };
        let stored = ReplayIdentity {
            scope,
            key,
            fingerprint,
        };
        replay_decision(requested, stored, owner, continuation)
    };
    assert_eq!(
        replay("other", "key", "other", false, false),
        ReplayDecision::Corrupt
    );
    assert_eq!(
        replay("scope", "other", "other", false, false),
        ReplayDecision::Corrupt
    );
    assert_eq!(
        replay("scope", "key", "other", false, false),
        ReplayDecision::NotFound
    );
    assert_eq!(
        replay("scope", "key", "other", true, true),
        ReplayDecision::IdempotencyConflict
    );
    assert_eq!(
        replay("scope", "key", "intent", true, false),
        ReplayDecision::IdempotencyConflict
    );
    assert_eq!(
        replay("scope", "key", "intent", true, true),
        ReplayDecision::Existing
    );
}

#[test]
fn claim_plan_preserves_fencing() {
    assert_eq!(plan_lane_claim(1, 2, true, 1), LaneClaimPlan::Corrupt);
    assert_eq!(
        plan_lane_claim(1, 1, true, 9223372036854775807),
        LaneClaimPlan::Busy
    );
    assert_eq!(
        plan_lane_claim(1, 1, false, 9223372036854775807),
        LaneClaimPlan::Corrupt
    );
    assert_eq!(
        plan_lane_claim(1, 1, false, 9223372036854775806),
        LaneClaimPlan::Claim {
            fence: 9223372036854775806,
            following_fence: 9223372036854775807
        }
    );
}

#[test]
fn lease_requires_every_retained_identity_field() {
    let claim = |agent, command, holder, fence, live| {
        let expected = ClaimIdentity {
            agent: "agent",
            command: "command",
            holder: "owner",
            fence: 1,
        };
        let current = ClaimIdentity {
            agent,
            command,
            holder,
            fence,
        };
        permits_claim(expected, current, live)
    };
    assert!(claim("agent", "command", "owner", 1, true));
    assert!(!claim("agent", "command", "owner", 1, false));
    assert!(!claim("other", "command", "owner", 1, true));
    assert!(!claim("agent", "other", "owner", 1, true));
    assert!(!claim("agent", "command", "other", 1, true));
    assert!(!claim("agent", "command", "owner", 2, true));
}
