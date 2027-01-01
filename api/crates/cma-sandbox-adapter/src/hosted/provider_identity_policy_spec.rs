verus! {

pub open spec fn provider_label_observations_equal(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left@ == right@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn provider_label_matches_rule(observed: Option<&str>, expected: Option<&str>, result: bool) -> bool {
    result == provider_label_observations_equal(observed, expected)
}

pub open spec fn provider_scope_matches_rule(
    sandbox: Option<&str>, expected_sandbox: &str,
    creator: Option<&str>, expected_creator: Option<&str>, result: bool,
) -> bool {
    result == (provider_label_observations_equal(sandbox, Some(expected_sandbox))
        && provider_label_observations_equal(creator, expected_creator))
}

pub open spec fn provider_exact_identity_rule(
    observed: &ProviderIdentityRef<'_>, expected: &ProviderIdentityRef<'_>, result: bool,
) -> bool {
    result == (observed.generation == expected.generation
        && observed.sandbox_id@ == expected.sandbox_id@
        && observed.image_sha256@ == expected.image_sha256@
        && observed.spec_fingerprint@ == expected.spec_fingerprint@
        && observed.runtime_contract@ == expected.runtime_contract@)
}

pub open spec fn provider_generation_matches_rule(observed: u64, expected: u64, result: bool) -> bool {
    result == (observed == expected)
}

pub open spec fn provider_candidate_count_rule(count: usize, result: bool) -> bool {
    result == (count <= 1)
}

pub open spec fn provider_inventory_distinct_rule(
    handle_inserted: bool, generation_inserted: Option<bool>, result: bool,
) -> bool {
    result == (handle_inserted && generation_inserted == Some(true))
}

pub open spec fn provider_lifecycle_bytes_rule(bytes: usize, result: bool) -> bool {
    result == (bytes <= 128)
}

pub open spec fn provider_lifecycle_state_scalar_rule(scalar: char, result: bool) -> bool {
    let code = scalar as u32;
    result == (32 <= code < 127 || code >= 160)
}

pub open spec fn provider_lifecycle_reason_length_rule(scalars: usize, result: bool) -> bool {
    result == (scalars <= 1_024)
}

pub open spec fn provider_lifecycle_reason_scalar_rule(scalar: char, result: bool) -> bool {
    let code = scalar as u32;
    result == (code == 9 || code == 10 || (32 <= code < 127 || code >= 160))
}

pub open spec fn provider_lifecycle_state_rule(trimmed: &str, result: bool) -> bool {
    result == (trimmed@.len() == 0)
}

}
