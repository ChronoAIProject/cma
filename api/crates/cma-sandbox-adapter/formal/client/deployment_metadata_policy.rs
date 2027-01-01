use cma_sandbox_adapter::deployment_metadata_policy::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub fn check_metadata_text(value: &str)
    requires cma_runtime_wire::provider_finality::provider_finality_identifier_rule(value@),
        value.spec_bytes().len() == 2,
{
    let fits = metadata_text_valid(value, 2);
    let small = metadata_text_valid(value, 1);
    assert(fits && !small); // checks metadata_text_rule with check_metadata_text in deployment_metadata_policy::metadata_keeps_original_positive_generation_and_labels
}

pub fn check_metadata_generation(first: &[u8], noncanonical: &[u8])
    requires first@.len() == 1, first@[0] == 49,
        noncanonical@.len() == 2, noncanonical@[0] == 48, noncanonical@[1] == 49,
{
    let canonical = metadata_generation(first);
    let leading_zero = metadata_generation(noncanonical);
    assert(ascii_decimal_sequence(first@));
    reveal_with_fuel(decimal_bytes_value, 2);
    assert(first@.drop_last() =~= Seq::<u8>::empty());
    assert(first@.last() == 49u8);
    assert(decimal_bytes_value(first@) == 1);
    assert(canonical == Some(1) && leading_zero is None); // checks metadata_generation_rule with check_metadata_generation in deployment_metadata_policy::metadata_keeps_original_positive_generation_and_labels
}

pub fn check_absolute_deployment_path(absolute: &[u8], nul: &[u8])
    requires absolute@.len() == 1, absolute@[0] == 47,
        nul@.len() == 2, nul@[0] == 47, nul@[1] == 0,
{
    let good = absolute_deployment_path(absolute);
    let bad = absolute_deployment_path(nul);
    assert(forall|i:int| 0 <= i < absolute@.len() ==> absolute@[i] != 0u8);
    assert(good && !bad); // checks absolute_deployment_path_rule with check_absolute_deployment_path in deployment_metadata_policy::deployment_refusals_keep_original_order
}

pub fn check_deployment_spec_admission(sandbox: &str)
    requires metadata_text_rule(sandbox, 256, true),
{
    let capacity = deployment_spec_admission(sandbox, 0, 2, &[], &[]);
    let paths = deployment_spec_admission(sandbox, 1, 2, &[], &[]);
    assert(capacity == DeploymentSpecAdmission::InvalidCapacity && paths == DeploymentSpecAdmission::InvalidPaths); // checks deployment_spec_admission_rule with check_deployment_spec_admission in deployment_metadata_policy::deployment_refusals_keep_original_order
}

pub fn check_fingerprint_metadata_included() {
    let owner = fingerprint_metadata_included("cma/control-plane");
    let allocation = fingerprint_metadata_included("cma/runtime-allocation-key");
    let image = fingerprint_metadata_included("cma/image-sha256");
    assert(!owner && !allocation && image); // checks fingerprint_metadata_included_rule with check_fingerprint_metadata_included in deployment_metadata_policy::deployment_refusals_keep_original_order
}

pub fn check_image_identity_matches() {
    let matching = image_identity_matches("alpha", "alpha");
    let differing = image_identity_matches("alpha", "beta");
    assert(matching && !differing); // checks image_identity_matches_rule with check_image_identity_matches in deployment_metadata_policy::deployment_refusals_keep_original_order
}

pub fn check_deployment_hash_length() {
    let zero = deployment_hash_length(0);
    let nonzero = deployment_hash_length(17);
    assert(zero == 0 && nonzero == 17); // checks deployment_hash_length_rule with check_deployment_hash_length in deployment_metadata_policy::fingerprint_framing_keeps_optional_timeout_and_length
}

pub fn check_deployment_hash_timeout() {
    let absent = deployment_hash_timeout(None);
    let present = deployment_hash_timeout(Some(0));
    let nonzero = deployment_hash_timeout(Some(37));
    assert(absent == (0, None) && present == (1, Some(0)) && nonzero == (1, Some(37))); // checks deployment_hash_timeout_rule with check_deployment_hash_timeout in deployment_metadata_policy::fingerprint_framing_keeps_optional_timeout_and_length
}

pub fn check_provider_metadata_admission() {
    let later: &'static str = "invalid";
    let lookup = |field: MetadataField| -> (answer: Option<&'static str>)
        ensures answer == match field { MetadataField::Sandbox => None, _ => Some(later) }
    { match field { MetadataField::Sandbox => None, _ => Some(later) } };
    assert(lookup.ensures((MetadataField::Sandbox,), None));
    assert(lookup.ensures((MetadataField::Specification,), Some(later)));
    assert(lookup.ensures((MetadataField::Image,), Some(later)));
    assert(lookup.ensures((MetadataField::Contract,), Some(later)));
    assert(lookup.ensures((MetadataField::Generation,), Some(later)));
    let result = provider_metadata_admission(lookup);
    assert(result == Err(ProviderMetadataRefusal::Missing(MetadataField::Sandbox))); // checks provider_metadata_admission_rule with check_provider_metadata_admission in deployment_metadata_policy::provider_metadata_preserves_first_refusal_and_actual_fields
}
}
