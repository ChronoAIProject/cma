verus! {
pub open spec fn retained_observation_rule(observed_revision: u64, current_revision: u64, activity_current: bool, exact_preimage: bool, result: bool) -> bool {
    !result == (current_revision < observed_revision || !activity_current || !exact_preimage)
}
}
