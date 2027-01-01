use cma_sandbox_domain::credential::{SandboxServiceGrant, SandboxServiceScopeRevision};
use cma_sandbox_domain::sandbox::service_access::replay::*;
use vstd::prelude::*;

verus! {

pub fn check_access_replay(
    scope: &SandboxServiceScopeRevision, next_scope: &SandboxServiceScopeRevision,
    grant: &SandboxServiceGrant, next_grant: &SandboxServiceGrant,
)
    requires scope.revision != next_scope.revision, grant.credential_generation_floor != next_grant.credential_generation_floor,
{
    let revised = access_replay_accepted(AccessReceipt::Revised { actual: scope, stored: scope }, true);
    let other_scope = access_replay_accepted(AccessReceipt::Revised { actual: scope, stored: next_scope }, true);
    let scope_record = access_replay_accepted(AccessReceipt::Revised { actual: scope, stored: scope }, false);
    let granted = access_replay_accepted(AccessReceipt::Granted { actual: Some(grant), stored: grant }, true);
    let other_grant = access_replay_accepted(AccessReceipt::Granted { actual: Some(grant), stored: next_grant }, true);
    let grant_record = access_replay_accepted(AccessReceipt::Granted { actual: Some(grant), stored: grant }, false);
    let nothing = access_replay_accepted(AccessReceipt::Granted { actual: None, stored: grant }, true);
    let ghost exact = revised && granted && !other_scope && !scope_record && !other_grant && !grant_record && !nothing;
    assert(exact); // checks access_replay_rule with service_access_replay_client::check_access_replay in service_access_replay::a_receipt_and_a_record_are_both_needed
}

} // verus!
