use cma_sandbox_ops::unavailable_credentials::rules::provider_authority_reason;
use vstd::prelude::*;

verus! {
pub fn check_provider_authority_reason_rule() {
    let reason = provider_authority_reason();
    assert(reason@ == "sandbox credentials require provider authentication authority"@); // checks provider_authority_reason_rule with unavailable_credentials_client::check_provider_authority_reason_rule in credential_material::unavailable_credentials_refuse_and_return_no_material
}
}
