verus! {

pub open spec fn output_coalesce_policy_rule(age_ns: u128, frames: usize, accepted: bool) -> bool {
    accepted == (1_000_000 <= age_ns as int <= 1_000_000_000 && 1 <= frames as int <= 128)
}

}
