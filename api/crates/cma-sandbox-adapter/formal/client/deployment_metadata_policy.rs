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
    assert(decimal_bytes_value(first@) == 1);
    assert(canonical == Some(1) && leading_zero is None); // checks metadata_generation_rule with check_metadata_generation in deployment_metadata_policy::metadata_keeps_original_positive_generation_and_labels
}
}
