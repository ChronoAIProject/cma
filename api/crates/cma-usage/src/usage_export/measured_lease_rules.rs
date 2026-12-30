#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_lease_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_lease_scope_rule(key, prefix, result)
))]
pub fn measured_lease_scope(key: &str, prefix: &str) -> bool {
    let key_bytes = key.as_bytes();
    let prefix_bytes = prefix.as_bytes();
    if key_bytes.len() < prefix_bytes.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant key_bytes@ == key.spec_bytes(), prefix_bytes@ == prefix.spec_bytes(),
            index <= prefix_bytes.len() <= key_bytes.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] key_bytes@[i] == prefix_bytes@[i],
        decreases prefix_bytes.len() - index
    ))]
    while index < prefix_bytes.len() {
        if key_bytes[index] != prefix_bytes[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimHolder<'a> {
    Member(&'a str),
    NextGeneration,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredClaimPlan<'a> {
    pub generation_min: i64,
    pub generation_end: i64,
    pub generation_step: i64,
    pub duration_ms: i64,
    pub holder: ClaimHolder<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_claim_plan_rule(member, result)
))]
pub fn measured_claim_plan(member: Option<&str>) -> MeasuredClaimPlan<'_> {
    MeasuredClaimPlan {
        generation_min: 0,
        generation_end: i64::MAX,
        generation_step: 1,
        duration_ms: 120_000,
        holder: match member {
            Some(member) => ClaimHolder::Member(member),
            None => ClaimHolder::NextGeneration,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_lease_clock_rule(claim, result)
))]
pub fn measured_lease_clock(claim: bool) -> &'static str {
    if claim {
        "$lte"
    } else {
        "$gt"
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_lease_seconds_rule(millis, result)
))]
pub fn measured_lease_seconds(millis: i64) -> Option<u64> {
    if millis <= -1000 {
        None
    } else {
        Some(millis.max(0) as u64 / 1000)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_lease_fenced_rule(matched_count, result)
))]
pub fn measured_lease_fenced(matched_count: u64) -> bool {
    matched_count == 1
}
