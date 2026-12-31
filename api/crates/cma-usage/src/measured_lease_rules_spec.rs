use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn measured_lease_scope_rule(key: &str, prefix: &str, accepted: bool) -> bool {
    let key = key.spec_bytes();
    let prefix = prefix.spec_bytes();
    accepted <==> prefix.len() <= key.len()
        && (forall |i: int| 0 <= i < prefix.len() ==> #[trigger] key[i] == prefix[i])
}

pub open spec fn measured_claim_plan_rule(member: Option<&str>, plan: MeasuredClaimPlan<'_>) -> bool {
    &&& plan.generation_min == 0
    &&& plan.generation_step == 1
    &&& plan.generation_end as int + plan.generation_step as int == i64::MAX as int + 1
    &&& plan.duration_ms == 2 * 60 * 1000
    &&& match member {
        Some(expected) => plan.holder matches ClaimHolder::Member(actual) && actual@ == expected@,
        None => plan.holder is NextGeneration,
    }
}

pub open spec fn measured_lease_clock_rule(claim: bool, operator: &str) -> bool {
    &&& (claim ==> operator@ == "$lte"@)
    &&& (!claim ==> operator@ == "$gt"@)
}

pub open spec fn measured_lease_seconds_rule(millis: i64, seconds: Option<u64>) -> bool {
    match seconds {
        None => millis <= -1000,
        Some(seconds) => -1000 < millis && (if millis < 0 {
            seconds == 0
        } else {
            &&& (seconds as int) * 1000 <= millis
            &&& (millis as int) < (seconds as int + 1) * 1000
        }),
    }
}

pub open spec fn measured_lease_fenced_rule(matched_count: u64, accepted: bool) -> bool {
    accepted <==> matched_count == 1
}

}
