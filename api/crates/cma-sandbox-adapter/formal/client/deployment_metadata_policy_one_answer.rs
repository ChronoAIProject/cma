use cma_sandbox_adapter::deployment_metadata_policy::*;
use vstd::prelude::*;

verus! {

#[verifier::prophetic]
/// The same inputs have one answer.
proof fn provider_metadata_admission_has_one_answer<'a, Call0: Fn(MetadataField) -> Option<&'a str>>(
    lookup: Call0, one: Result<ProviderMetadataView<'a>, ProviderMetadataRefusal>, other: Result<ProviderMetadataView<'a>, ProviderMetadataRefusal>,
)
    requires
        provider_metadata_lookup_defined(lookup),
        provider_metadata_admission_rule(lookup, one),
        provider_metadata_admission_rule(lookup, other),
    ensures
        one == other,
{
}

}
