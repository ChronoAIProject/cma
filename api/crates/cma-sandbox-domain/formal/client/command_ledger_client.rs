use cma_sandbox_domain::command_ledger::*;
use vstd::prelude::*;

verus! {

pub fn replay_requires_exact_authority() {
    let requested = ReplayIdentity { scope: "same", key: "key", fingerprint: "new" };
    let stored = ReplayIdentity { scope: "same", key: "key", fingerprint: "old" };
    let result = replay_decision(requested, stored, false, true);
    assert(result is NotFound); // checks exact_replay with replay_requires_exact_authority in replay_respects_error_priority
}

pub fn claim_uses_one_fence_step() {
    let result = plan_lane_claim(1, 1, false, 9223372036854775806);
    assert(result is Claim && result->Claim_fence == 9223372036854775806 && result->Claim_following_fence == 9223372036854775807); // checks lane_claim_effect with claim_uses_one_fence_step in claim_plan_preserves_fencing
}

pub fn mismatched_holder_cannot_claim() {
    let expected = ClaimIdentity { agent: "agent", command: "command", holder: "owner", fence: 1 };
    let current = ClaimIdentity { agent: "agent", command: "command", holder: "other", fence: 1 };
    let result = permits_claim(expected, current, true);
    assert(!result); // checks live_claim_authority with mismatched_holder_cannot_claim in lease_requires_every_retained_identity_field
}

} // verus!
