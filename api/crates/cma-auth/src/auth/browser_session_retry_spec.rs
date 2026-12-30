verus! {

pub open spec fn publication_retry_result(
    previous_generation: u64,
    current_generation: u64,
    exact_custody: bool,
    usable_owner_credential: bool,
    allowed: bool,
) -> bool {
    allowed == (usable_owner_credential
        && previous_generation <= current_generation
        && (exact_custody || previous_generation < current_generation))
}

}
