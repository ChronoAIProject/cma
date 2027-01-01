//! Decide whether this approval observes provider consent.

use layer2_core::resource_access::CredentialSource;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("approval_consent_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_observes_provider(source, result)))]
pub fn observes_provider_consent<Time>(source: CredentialSource<Time>) -> bool {
    matches!(source, CredentialSource::Independent { .. })
}
