verus! {

pub open spec fn pause_inactivity_admission(
    requested_at: Option<u64>, eligible_at: Option<u64>, always_on: Option<bool>, result: bool,
) -> bool {
    result == (requested_at is Some && eligible_at is Some
        && requested_at->Some_0 >= eligible_at->Some_0 && always_on != Some(true))
}

}
