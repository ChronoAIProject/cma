use cma_sandbox_domain::credential::{
    same_credential_receipt, same_credential_state, SandboxCredentialAuthority,
    SandboxCredentialState,
};
use vstd::prelude::*;

verus! {

pub fn check_credential_receipt_equality(present: &Option<SandboxCredentialAuthority>)
    requires present is Some,
{
    let absent = None;
    let both_absent = same_credential_receipt(&absent, &absent);
    let absent_and_present = same_credential_receipt(&absent, present);
    let both_present = same_credential_receipt(present, present);
    assert(both_absent && !absent_and_present && both_present); // checks credential_receipt_equality_rule with credential_state_equality_client::check_credential_receipt_equality in service_access_successor::complete_credential_equality_detects_every_custody_field
}

pub fn check_credential_state_equality(
    saved: &SandboxCredentialState, different_delivery: &SandboxCredentialState,
)
    requires saved.delivered != different_delivery.delivered,
{
    let identical = same_credential_state(saved, saved);
    let wrong_delivery = same_credential_state(saved, different_delivery);
    assert(identical && !wrong_delivery); // checks credential_state_equality_rule with credential_state_equality_client::check_credential_state_equality in service_access_successor::complete_credential_equality_detects_every_custody_field
}

} // verus!
