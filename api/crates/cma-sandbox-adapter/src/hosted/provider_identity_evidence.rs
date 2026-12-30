//! Compare the retained deployment identity against a provider observation.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_identity_evidence_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ProviderIdentityEvidence<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub image: &'a str,
    pub fingerprint: &'a str,
    pub contract: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_observation_identity_rule(observed, expected, result)))]
pub fn matching_provider_identity(
    observed: ProviderIdentityEvidence<'_>,
    expected: ProviderIdentityEvidence<'_>,
) -> bool {
    observed.sandbox == expected.sandbox
        && observed.generation == expected.generation
        && observed.image == expected.image
        && observed.fingerprint == expected.fingerprint
        && observed.contract == expected.contract
}
