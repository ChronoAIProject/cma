verus! {

pub open spec fn billing_lease_clock_rule(wall: i64, elapsed: u64, now: i64) -> bool {
    let signed = if elapsed as int <= i64::MAX as int {
        elapsed as int
    } else {
        elapsed as int - 18446744073709551616
    };
    let sum = wall as int + signed;
    if sum > i64::MAX as int {
        now == i64::MAX
    } else if sum < i64::MIN as int {
        now == i64::MIN
    } else {
        now as int == sum
    }
}

pub open spec fn billing_claim_loss_rule(post_started: bool, error: &str) -> bool {
    if post_started {
        error@ == "provider_outcome_unknown"@
    } else {
        error@ == "billing_claim_lost"@
    }
}

}
