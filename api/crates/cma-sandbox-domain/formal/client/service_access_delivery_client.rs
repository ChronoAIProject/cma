use cma_sandbox_domain::credential::SandboxCredentialAuthority;
use cma_sandbox_domain::sandbox::service_access::live_delivery_authority_matches;
use vstd::prelude::*;

verus! {

pub fn check_live_delivery_authority(
    delivered: &SandboxCredentialAuthority, changed_expiry: &SandboxCredentialAuthority,
)
    requires
        delivered.generation == changed_expiry.generation,
        delivered.provider_key_id@ == changed_expiry.provider_key_id@,
        delivered.provider_state_version == changed_expiry.provider_state_version,
        delivered.issued_at@ == changed_expiry.issued_at@,
        delivered.expires_at@ != changed_expiry.expires_at@,
        delivered.grant_fingerprint@ == changed_expiry.grant_fingerprint@,
{
    let exact = live_delivery_authority_matches(delivered, delivered);
    let changed = live_delivery_authority_matches(delivered, changed_expiry);
    assert(exact && !changed); // checks live_delivery_authority_rule with service_access_delivery_client::check_live_delivery_authority in service_access_successor::credential_authority_requires_every_receipt_field
}

} // verus!
