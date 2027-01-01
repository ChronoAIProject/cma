verus! {

pub open spec fn retirement_capture_matches_owner_rule(
    active: (u32, &str, &str, u64),
    observed: (u32, &str, &str, u64),
) -> bool {
    (active.0, active.1@, active.2@, active.3)
        == (observed.0, observed.1@, observed.2@, observed.3)
}

}
