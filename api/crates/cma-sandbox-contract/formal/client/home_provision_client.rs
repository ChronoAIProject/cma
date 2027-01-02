use cma_runtime_wire::home_volume::{volume_scope_text, HomeVolumeRequest};
use cma_sandbox_contract::home_finality::*;
use vstd::prelude::*;

verus! {

pub fn check_home_attachment_validation() {
    let refused = home_attachment_validation(Err(17u32), "original", "foreign");
    let accepted = home_attachment_validation::<u32>(Ok(()), "original", "original");
    assert(refused == Err(HomeAttachmentRefusal::Receipt(17u32)) && accepted is Ok); // checks home_attachment_validation_result with home_provision_client::check_home_attachment_validation in home_provision::home_provision_validation_preserves_first_refusal_and_original_scope
}

pub fn check_home_provision_validation(scope: &str, other: &str)
    requires scope@ != other@
{
    let refused = home_provision_validation::<u32>(HomeProvisionObservation::Identity { provider_scope: scope, request_scope: Some(other), operation: "", resource_version: "", response_digest: "" });
    let prior = home_provision_validation(HomeProvisionObservation::Scope(Err(17u32)));
    let attachment = home_provision_validation::<u32>(HomeProvisionObservation::Scope(Ok(())));
    assert(refused is ForeignScope && prior == HomeProvisionAction::Refuse(17u32) && attachment is ReadAttachment); // checks home_provision_validation_result with home_provision_client::check_home_provision_validation in home_provision::home_provision_validation_preserves_first_refusal_and_original_scope
}

pub fn check_home_provision_original(request: &HomeVolumeRequest, scope: &str)
    requires request.scope matches Some(stored) && volume_scope_text(&stored) == scope@
{
    let accepted = home_provision_original::<u32>(Ok(()), ("operation", "operation"), request, request, false, scope);
    let refused = home_provision_original(Err(17u32), ("operation", "operation"), request, request, false, scope);
    let native = home_provision_original::<u32>(Ok(()), ("operation", "operation"), request, request, true, scope);
    assert(accepted && !refused && !native); // checks home_provision_original_result with home_provision_client::check_home_provision_original in home_provision::home_provision_validation_preserves_first_refusal_and_original_scope
}

}
