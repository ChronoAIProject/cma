use cma_sandbox_domain::{
    credential::{SandboxCredentialAuthority, SandboxCredentialSource, SandboxSignInState},
    lease::LeaseObservation,
    profiles::ModelAccess,
    runtime_binding::RuntimeBinding,
    provision::SandboxWorkLease,
    sandbox::launch_recovery::{
        failed_service_grant_is_bound, initial_credential_matches, launch_origin_matches,
        launch_runtime_identity_matches, repair_work_is_quiescent, launch_credential_time_matches, launch_bound_time_matches, launch_replay_route, next_launch_repair_revision, provision_replay_credential, settled_replay_credential, sign_in_matches_model, unique_reached_service,
        valid_safe_text, valid_work_schedule, LaunchCredentialSnapshot, LaunchRepairReplay,
    },
    sandbox::TypedFailure,
    sandbox_origin::{sandbox_origin_identity, SandboxOrigin},
    status::SandboxStatus,
};
use cma_types::ServiceId;
use vstd::prelude::*;

verus! {

pub fn check_launch_origin(matching: &SandboxOrigin, foreign: &SandboxOrigin)
    requires
        sandbox_origin_identity(matching) == (1, "a"@),
        sandbox_origin_identity(foreign) == (1, "b"@),
{
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
    }
    let accepted = launch_origin_matches(matching, "a");
    let rejected = launch_origin_matches(foreign, "a");
    let manual = launch_origin_matches(&SandboxOrigin::Manual, "a");
    assert(accepted && !rejected && !manual); // checks launch_origin_match_rule with launch_recovery_client::check_launch_origin in launch_recovery_cases::launch_recovery_uses_the_exact_origin
}

pub fn check_launch_safe_text() {
    proof {
        reveal_strlit("a");
        reveal_strlit(" a");
        reveal_with_fuel(vstd::utf8::encode_utf8, 3);
    }
    let limit = valid_safe_text("a", 1);
    let over_limit = valid_safe_text("a", 0);
    let padded = valid_safe_text(" a", 2);
    assert(limit && !over_limit && !padded); // checks launch_safe_text_rule with launch_recovery_client::check_launch_safe_text in launch_recovery_cases::launch_recovery_text_checks_bytes_and_control_scalars
}

pub fn check_launch_work_schedule(time: &str, frozen: &Option<SandboxWorkLease>)
    requires
        cma_types::clock::utc_text_result(time, Some(25)),
        frozen is Some,
        frozen->Some_0.fence == 8,
        frozen->Some_0.holder@ == "worker"@,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(frozen->Some_0.expires_at@), Some(25)),
{
    proof {
        reveal_strlit("worker");
        reveal_with_fuel(vstd::utf8::encode_utf8, 7);
    }
    let same = valid_work_schedule(time, 8, frozen);
    let live = valid_work_schedule(time, 9, frozen);
    assert(!same && live); // checks launch_work_schedule_rule with launch_recovery_client::check_launch_work_schedule in launch_recovery_cases::launch_recovery_work_requires_an_earlier_lease_fence
}

pub fn check_launch_sign_in() {
    let allowed = sign_in_matches_model(ModelAccess::OwnCredentials, SandboxSignInState::Required);
    let denied = sign_in_matches_model(ModelAccess::ChronoaiManaged, SandboxSignInState::Required);
    assert(allowed && !denied); // checks launch_sign_in_rule with launch_recovery_client::check_launch_sign_in in launch_recovery_cases::launch_recovery_keeps_model_sign_in_modes
}

pub fn check_initial_credential(credential: LaunchCredentialSnapshot)
    requires credential.delivered, credential.generation == 0,
        credential.reaches@.len() > 0, credential.revocations@.len() == 0,
        credential.current is None, credential.pending is None, credential.sign_in is NotRequired,
{
    let early_delivery = initial_credential_matches(credential, ModelAccess::ChronoaiManaged);
    assert(!early_delivery); // checks launch_initial_credential_rule with launch_recovery_client::check_initial_credential in launch_recovery_cases::launch_recovery_refuses_delivery_before_the_first_generation
}

pub fn check_unique_reached_service(services: &[ServiceId])
    requires services@.len() == 2,
        services@[0].0@ == "a"@, services@[1].0@ == "a"@,
{
    proof { reveal_strlit("a"); }
    let repeated = unique_reached_service("a", services);
    let missing = unique_reached_service("a", &[]);
    assert(!repeated && !missing); // checks launch_unique_service_rule with launch_recovery_client::check_unique_reached_service in launch_recovery_cases::launch_recovery_binds_one_exact_service
}

pub fn check_failed_service_grant(failure: &Option<TypedFailure>, services: &[ServiceId])
    requires failure is Some, failure->Some_0.class@ == "different"@,
        failure->Some_0.detail@ == "a"@, services@.len() == 1, services@[0].0@ == "a"@,
{
    proof {
        reveal_strlit("different");
        reveal_strlit("service_not_granted");
        reveal_strlit("a");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
    }
    let rejected = failed_service_grant_is_bound(failure, services);
    assert(!rejected); // checks launch_failed_grant_rule with launch_recovery_client::check_failed_service_grant in launch_recovery_cases::launch_recovery_binds_one_exact_service
}

pub fn check_launch_replay_route(running: &LeaseObservation, rollback: &LeaseObservation)
    requires running.kind is ProvisionSandbox, running.phase is Executing,
        rollback.kind is ProvisionSandbox, rollback.phase is FencingRollback,
{
    let pending = launch_replay_route(SandboxStatus::Provisioning, Some(running), 2);
    let rejected = launch_replay_route(SandboxStatus::Provisioning, Some(rollback), 0);
    let settled = launch_replay_route(SandboxStatus::Active, Some(running), 0);
    let excess = launch_replay_route(SandboxStatus::Active, Some(running), 1);
    assert(pending is Provisioning && rejected is Ineligible && settled is Settled && excess is Ineligible); // checks launch_replay_route_rule with launch_recovery_client::check_launch_replay_route in launch_recovery_cases::launch_recovery_replay_keeps_the_provision_phase
}

pub fn check_provision_replay_credential(credential: LaunchCredentialSnapshot)
    requires !credential.delivered, credential.pending is Some, credential.current is None,
        credential.generation == 1, credential.reaches@.len() > 0,
        credential.revocations@.len() == 0,
{
    let candidate = provision_replay_credential(credential);
    assert(candidate is Some && *candidate->Some_0.authority == credential.pending->Some_0 && candidate->Some_0.generation == 1); // checks launch_provision_credential_rule with launch_recovery_client::check_provision_replay_credential in launch_recovery_cases::launch_replay_borrows_only_the_eligible_credential
}

pub fn check_settled_replay_credential(credential: LaunchCredentialSnapshot)
    requires credential.delivered, credential.pending is None, credential.current is Some,
        credential.generation == 2, credential.reaches@.len() > 0,
        credential.revocations@.len() == 0,
{
    let candidate = settled_replay_credential(credential);
    assert(candidate is Some && *candidate->Some_0.authority == credential.current->Some_0 && candidate->Some_0.generation == 2); // checks launch_settled_credential_rule with launch_recovery_client::check_settled_replay_credential in launch_recovery_cases::launch_replay_borrows_only_the_eligible_credential
}

pub fn check_launch_bound_time(at: &str, earlier: &str, invalid: &str)
    requires
        cma_types::clock::utc_text_result(at, Some(2)),
        cma_types::clock::utc_text_result(earlier, Some(1)),
        cma_types::clock::utc_text_result(invalid, None),
{
    let equal = launch_bound_time_matches(at, at);
    let before = launch_bound_time_matches(at, earlier);
    let malformed = launch_bound_time_matches(at, invalid);
    assert(equal && !before && !malformed); // checks launch_bound_time_rule with launch_recovery_client::check_launch_bound_time in launch_recovery_cases::launch_recovery_allows_binding_at_the_update_time
}

pub fn check_launch_repair_revision(revision: u64) {
    let last = next_launch_repair_revision(u64::MAX - 1);
    let full = next_launch_repair_revision(u64::MAX);
    assert(last == Some(u64::MAX) && full is None); // checks launch_repair_revision_rule with launch_recovery_client::check_launch_repair_revision in launch_recovery_cases::launch_repair_revision_refuses_exhaustion
    let actual = next_launch_repair_revision(revision);
    assert(actual is Some <==> revision < u64::MAX);
    assert(actual is Some ==> actual->Some_0 as int == revision as int + 1);
}

pub fn check_launch_credential_time(
    authority: &SandboxCredentialAuthority, updated: &str, supplied: &SandboxCredentialSource,
)
    requires
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(authority.issued_at@), Some(20)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(authority.expires_at@), Some(20)),
        cma_types::clock::utc_text_result(updated, Some(20)),
        supplied is Provided,
{
    let expired = launch_credential_time_matches(&SandboxCredentialSource::Managed, authority, updated);
    let external = launch_credential_time_matches(supplied, authority, updated);
    assert(!expired && external); // checks launch_credential_time_rule with launch_recovery_client::check_launch_credential_time in launch_recovery_cases::launch_recovery_managed_expiry_must_follow_issue
}

pub fn check_launch_quiescent_work(ready_at: &str, foreign: &LeaseObservation)
    requires cma_types::clock::utc_text_result(ready_at, Some(25)), foreign.kind is RetireSandbox,
{
    let idle = repair_work_is_quiescent(None, &None, 0, ready_at);
    let busy = repair_work_is_quiescent(None, &None, 1, ready_at);
    let mismatch = repair_work_is_quiescent(Some(foreign), &None, 0, ready_at);
    assert(idle && !busy && !mismatch); // checks launch_quiescent_work_rule with launch_recovery_client::check_launch_quiescent_work in launch_recovery_cases::launch_repair_requires_quiescent_work
}

pub fn check_launch_runtime_identity(runtime: &RuntimeBinding)
    requires runtime.provision_generation == Some(4), runtime.boot_id is Some,
        runtime.boot_id->Some_0@ == "00000000000000000000000000000000"@,
{
    proof {
        reveal_strlit("00000000000000000000000000000000");
        vstd::string::is_ascii_spec_bytes("00000000000000000000000000000000");
        let bytes = vstd::utf8::encode_utf8(runtime.boot_id->Some_0@);
        assert(bytes.len() == 32);
        assert forall|index: int| 0 <= index < 32 implies #[trigger] bytes[index] == b'0' by {
            assert(bytes[index] == "00000000000000000000000000000000"@ [index] as u8);
        };
    }
    let current = launch_runtime_identity_matches(runtime, 4);
    let displaced = launch_runtime_identity_matches(runtime, 5);
    assert(current && !displaced); // checks launch_runtime_identity_rule with launch_recovery_client::check_launch_runtime_identity in launch_recovery_cases::launch_recovery_requires_the_exact_boot_and_generation
}

}
