use cma_sandbox_domain::credential::SandboxCredentialAuthority;
use cma_sandbox_domain::sandbox::service_access::{
    live_delivery_authority_matches, live_service_delivery_runtime_matches,
    revive_credential_generation_allowed, revive_service_access_authority_matches, route_live_service_delivery,
    route_scoped_live_service_delivery, LiveServiceDelivery,
};
use cma_sandbox_domain::lease::{LeaseObservation, MajorOpKind, OpExecPhase};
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

pub fn check_revive_service_access_authority(runtime: &RuntimeBinding, lease: LeaseObservation<'_>)
    requires
        runtime.provision_generation == Some(4),
        lease.kind is ReviveSandbox,
        lease.phase is Executing,
        lease.fence == 5,
{
    let owner = lease.owner;
    let duplicate = LeaseObservation {
        id: lease.id, kind: lease.kind, fence: lease.fence, owner,
        until_ms: lease.until_ms, deadline_ms: lease.deadline_ms, phase: lease.phase, origin: lease.origin,
    };
    let exact = revive_service_access_authority_matches(Some(runtime), 4, Some(duplicate), owner, 5);
    let fenced = revive_service_access_authority_matches(Some(runtime), 4, Some(lease), owner, 6);
    assert(exact && !fenced); // checks revive_service_access_authority_rule with service_access_delivery_client::check_revive_service_access_authority in service_access_rules::revive_credential_checks_current_fence_and_runtime
    let missing_lease = revive_service_access_authority_matches(Some(runtime), 4, None, owner, 5);
    assert(!missing_lease);
}

pub fn check_scoped_live_service_delivery(receipt: &SandboxCredentialAuthority)
    requires receipt.grant_fingerprint@ == "effective"@,
{
    proof {
        reveal_strlit("effective");
        reveal_strlit("other");
    }
    let mismatch = route_scoped_live_service_delivery("other", Some(receipt), None, receipt);
    assert(mismatch is Refuse); // checks scoped_live_service_delivery_rule with service_access_delivery_client::check_scoped_live_service_delivery in service_access_rules::live_delivery_requires_exact_effective_fingerprint
    let matched = route_scoped_live_service_delivery("effective", Some(receipt), None, receipt);
    assert(matched is Replay);
}

pub fn check_revive_credential_generation() {
    let pending = revive_credential_generation_allowed(7, Some(7), true, 8, 9);
    assert(!pending); // checks revive_credential_generation_rule with service_access_delivery_client::check_revive_credential_generation in service_access_rules::revive_generation_requires_an_empty_pending_slot_and_a_checked_successor
    let fresh = revive_credential_generation_allowed(7, Some(7), false, 8, 9);
    let newer = revive_credential_generation_allowed(7, Some(8), false, 8, 9);
    let overflow = revive_credential_generation_allowed(7, None, false, u64::MAX, 0);
    assert(fresh && !newer && !overflow);
}

}
