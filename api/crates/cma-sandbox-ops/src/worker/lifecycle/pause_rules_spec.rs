verus! {

pub open spec fn optional_text(text: Option<&str>) -> Option<Seq<char>> {
    match text {
        Some(value) => Some(value@),
        None => None,
    }
}

pub open spec fn binding_fields(binding: PauseBinding<'_>) -> (Seq<char>, Seq<char>, Option<Seq<char>>, Option<u64>, Seq<char>) {
    (binding.runtime_id@, binding.runtime_version@, optional_text(binding.boot_id), binding.generation, binding.bound_at@)
}

pub open spec fn pause_publication_rule(
    pausing: bool,
    current: Option<PauseBinding<'_>>,
    receipt: PauseBinding<'_>,
    current_home: Option<&str>,
    receipt_home: &str,
    allowed: bool,
) -> bool {
    allowed == (pausing && optional_text(current_home) == Some(receipt_home@)
        && match current {
            Some(binding) => binding_fields(binding) == binding_fields(receipt),
            None => false,
        })
}

pub open spec fn cancelled_pause_rule(
    observed: CancelledPauseObservation<'_>,
    target: CancelledPauseTarget<'_>,
    allowed: bool,
) -> bool {
    allowed == (observed.pausing
        && (observed.sandbox_id@, observed.runtime_id@, optional_text(observed.boot_id), observed.generation, optional_text(observed.home_identity))
            == (target.sandbox_id@, target.runtime_id@, Some(target.boot_id@), Some(target.generation), Some(target.home_identity@)))
}

pub open spec fn pause_authority_rule(sandbox_resource: bool, claim_id: &str, observed_id: &str, pause_operation: bool, expected_phase: bool, pausing: bool, allowed: bool) -> bool {
    allowed == ((claim_id@, sandbox_resource, pause_operation, expected_phase, pausing)
        == (observed_id@, true, true, true, true))
}

}
