use cma_sandbox_domain::credential::SandboxCredentialAuthority;
use cma_sandbox_domain::sandbox::service_access::{
    live_delivery_authority_matches, live_service_delivery_runtime_matches, route_live_service_delivery, LiveServiceDelivery,
};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::status::SandboxStatus;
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
    assert(exact && !changed); // checks live_delivery_authority_rule with service_access_delivery_client::check_live_delivery_authority in service_access_rules::live_delivery_keeps_exact_receipt_and_previous_key
}

pub fn check_live_service_delivery(
    previous: &SandboxCredentialAuthority, delivered: &SandboxCredentialAuthority,
)
    requires previous.provider_key_id@ != delivered.provider_key_id@,
{
    let replay = route_live_service_delivery(Some(delivered), None, delivered);
    let repeated_pending = route_live_service_delivery(Some(delivered), Some(delivered), delivered);
    assert(replay is Replay && repeated_pending is Refuse); // checks live_service_delivery_rule with service_access_delivery_client::check_live_service_delivery in service_access_rules::live_delivery_keeps_exact_receipt_and_previous_key
    let fresh = route_live_service_delivery(Some(previous), Some(delivered), delivered);
    match fresh {
        LiveServiceDelivery::Install { previous: retired } => assert(retired == previous),
        _ => assert(false),
    }
    let missing_previous = route_live_service_delivery(None, Some(delivered), delivered);
    assert(missing_previous is Refuse);
    let wrong_pending = route_live_service_delivery(Some(previous), Some(previous), delivered);
    assert(wrong_pending is Refuse);
}

pub fn check_live_service_delivery_runtime(retained: &RuntimeBinding, changed_boot: &RuntimeBinding)
    requires
        retained.provision_generation == Some(1),
        retained.provision_generation == changed_boot.provision_generation,
        retained.boot_id is Some,
        changed_boot.boot_id is None,
        retained.runtime_id@ == changed_boot.runtime_id@,
        retained.runtime_version@ == changed_boot.runtime_version@,
        retained.bound_at@ == changed_boot.bound_at@,
{
    let accepted = live_service_delivery_runtime_matches(SandboxStatus::Active, Some(retained), retained, 7, 7);
    let different_boot = live_service_delivery_runtime_matches(SandboxStatus::Active, Some(retained), changed_boot, 7, 7);
    assert(accepted && !different_boot); // checks live_service_delivery_runtime_rule with service_access_delivery_client::check_live_service_delivery_runtime in service_access_rules::live_delivery_checks_exact_runtime_before_custody
    let different_generation = live_service_delivery_runtime_matches(SandboxStatus::Active, Some(retained), retained, 7, 8);
    let paused = live_service_delivery_runtime_matches(SandboxStatus::Paused, Some(retained), retained, 7, 7);
    let absent = live_service_delivery_runtime_matches(SandboxStatus::Active, None, retained, 7, 7);
    assert(!different_generation && !paused && !absent);
}

}
