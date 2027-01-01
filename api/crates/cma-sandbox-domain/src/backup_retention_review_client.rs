use super::*;

verus! {

#[allow(dead_code)]
fn check_backup_counter_successor(value: u64) {
    let next = backup_counter_successor(value);
    let max = 9_223_372_036_854_775_807u64;
    let ghost exact = match next {
        Some(after) => value < max && after as int == value as int + 1,
        None => value >= max,
    };
    assert(exact); // checks backup_counter_successor_rule as backup-counter with check_backup_counter_successor in backup_counter_successor_refuses_past_the_signed_store_bound
}

#[allow(dead_code)]
fn check_backup_claim_authority(eligible: bool, pins: u32, live: bool, expected: u64, actual: u64) {
    let allowed = backup_claim_authority(eligible, pins, live, expected, actual);
    assert(allowed == (eligible && pins == 0 && !live && actual == expected)); // checks backup_claim_authority_rule as backup-claim-authority with check_backup_claim_authority in home_backup::deletion_claim_refusal_precedence_and_independent_counter_limits
}

}
