use cma_sandbox_domain::provision::{RetirementAuthorityVersion, RetirementCredentialRecovery};
use vstd::prelude::*;

verus! {

pub fn check_retirement_credential_admission(
    recovery: &RetirementCredentialRecovery,
    authority: RetirementAuthorityVersion,
) {
    let accepted = recovery.admits(authority);
    assert(accepted ==> authority.token_generation is Some || recovery.previous_token_generation is None); // checks retirement_credential_admission with retirement_credential_client::check_retirement_credential_admission in retirement_credential::retirement_credential_requires_fresh_scope_authority
    assert(recovery.previous_token_generation is Some && authority.scope@ != recovery.expected_scope@ ==> !accepted);
}

pub fn check_retirement_credential_replacement(
    recovery: RetirementCredentialRecovery,
    authority: RetirementAuthorityVersion,
) {
    let next = recovery.replacement_admission(authority);
    assert(next is Some ==> next->Some_0.admitted == Some(authority)); // checks retirement_credential_replacement with retirement_credential_client::check_retirement_credential_replacement in retirement_credential::retirement_replacement_preserves_exact_authority
    assert(authority.token_generation is None ==> next is None);
    assert(next is Some ==> !next->Some_0.authorization_updated && next->Some_0.expected_scope@ == authority.scope@);
}

} // verus!
