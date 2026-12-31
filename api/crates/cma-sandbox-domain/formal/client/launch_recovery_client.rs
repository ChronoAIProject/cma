use cma_sandbox_domain::{
    SandboxModelError,
    binding::endpoint::valid_tool_endpoint,
    credential::{SandboxCredentialAuthority, SandboxCredentialSource, SandboxSignInState},
    execution::ProvisioningExecution,
    lease::{lease_facts, ActiveOpLease, LeaseObservation},
    profiles::ModelAccess,
    runtime_binding::RuntimeBinding,
    provision::SandboxWorkLease,
    sandbox::launch_recovery::{
        install_launch_change, LaunchRepairChange,
        LaunchRepairPermit, rules::launch_ready_runtime, LaunchRuntimeReady, LaunchRuntimeStart, launch_runtime_candidate, launch_scoped_home, launch_checked_runtime, validated_launch_candidate,
        launch_failure_is_eligible, launch_replay_is_admitted, launch_repair_work_matches,
        LaunchWorkObservation, launch_runtime_details_match, initial_lifecycle_matches, InitialLifecycle,
        plan_launch_repair, launch_authority_matches, launch_replay_credentials_match, ReplayCredentialAuthority,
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
    let supplied_time = launch_credential_time_matches(supplied, authority, updated);
    assert(!expired && supplied_time); // checks launch_credential_time_rule with launch_recovery_client::check_launch_credential_time in launch_recovery_cases::launch_recovery_managed_expiry_must_follow_issue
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

pub fn check_tool_endpoint(endpoint: &str)
    requires
        vstd::utf8::encode_utf8(endpoint@).len() == 4096,
        forall|i: int| 0 <= i < endpoint@.len() ==>
            ! (#[trigger] endpoint@[i]).is_whitespace() && (endpoint@[i] as u32) >= 32
                && ((endpoint@[i] as u32) < 127 || (endpoint@[i] as u32) > 159),
{
    let at_limit = valid_tool_endpoint(endpoint);
    let missing = valid_tool_endpoint("");
    proof { reveal_strlit(""); }
    assert(at_limit && !missing); // checks tool_endpoint_rule with launch_recovery_client::check_tool_endpoint in launch_recovery_cases::launch_credential_endpoint_has_a_byte_limit
}

pub fn check_credential_managed(source: &SandboxCredentialSource)
    requires source is ManagedConnection,
{
    let managed = source.is_managed();
    let supplied = SandboxCredentialSource::Provided { key_sha256: String::new() }.is_managed();
    assert(managed && !supplied); // checks credential_managed_rule with launch_recovery_client::check_credential_managed in launch_recovery_cases::launch_credential_source_is_exact
}

pub open spec fn supplied_digest(source: &SandboxCredentialSource) -> Seq<char> {
    match source {
        SandboxCredentialSource::Provided { key_sha256 } => key_sha256@,
        _ => Seq::empty(),
    }
}

pub fn check_credential_source(source: &SandboxCredentialSource)
    requires source is Provided,
        vstd::utf8::encode_utf8(supplied_digest(source)).len() == 64,
        forall|i: int| 0 <= i < 64 ==>
            #[trigger] vstd::utf8::encode_utf8(supplied_digest(source))[i] == b'a',
{
    let valid = source.validate();
    let empty = SandboxCredentialSource::Provided { key_sha256: String::new() }.validate();
    assert(valid && !empty); // checks credential_source_rule with launch_recovery_client::check_credential_source in launch_recovery_cases::launch_credential_source_is_exact
}

pub fn check_credential_receipt(
    source: &SandboxCredentialSource, authority: &SandboxCredentialAuthority,
)
    requires
        source is Provided,
        vstd::utf8::encode_utf8(supplied_digest(source)).len() == 64,
        forall|i: int| 0 <= i < 64 ==>
            #[trigger] vstd::utf8::encode_utf8(supplied_digest(source))[i] == b'a',
        authority.provider_state_version == 2,
        authority.expires_at@.len() == 0,
        vstd::utf8::encode_utf8(authority.provider_key_id@) ==
            vstd::utf8::encode_utf8("provided-"@) + vstd::utf8::encode_utf8(supplied_digest(source)),
{
    let wrong_version = source.accepts(authority);
    proof {
        reveal_strlit("provided-");
        vstd::string::is_ascii_spec_bytes("provided-");
    }
    assert(!wrong_version); // checks credential_receipt_rule with launch_recovery_client::check_credential_receipt in launch_recovery_cases::launch_credential_receipt_matches_source
}

pub fn check_launch_authority(authority: &SandboxCredentialAuthority, updated: &str)
    requires authority.generation == 3,
        authority.provider_key_id@ == "a"@,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(authority.issued_at@), Some(10)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(authority.expires_at@), Some(20)),
        cma_types::clock::utc_text_result(updated, Some(10)),
{
    proof {
        reveal_strlit("a");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
    }
    let source = SandboxCredentialSource::Managed;
    let accepted = launch_authority_matches(&source, ReplayCredentialAuthority { authority, generation: 3 }, updated);
    let stale = launch_authority_matches(&source, ReplayCredentialAuthority { authority, generation: 2 }, updated);
    assert(accepted && !stale); // checks launch_authority_rule with launch_recovery_client::check_launch_authority in launch_recovery_cases::launch_replay_checks_selected_authority
}

pub fn check_launch_replay_custody(
    lease: &LeaseObservation, custody: LaunchCredentialSnapshot, updated: &str,
)
    requires
        lease.kind is ProvisionSandbox, lease.phase is Executing,
        custody.reaches@.len() > 0, custody.generation == 0, !custody.delivered,
        custody.pending is None, custody.current is None, custody.revocations@.len() == 0,
        custody.sign_in is NotRequired,
{
    let source = SandboxCredentialSource::Managed;
    let pending = launch_replay_credentials_match(
        SandboxStatus::Provisioning, Some(lease), 0, custody, &source, ModelAccess::ChronoaiManaged, updated,
    );
    let active = launch_replay_credentials_match(
        SandboxStatus::Active, Some(lease), 0, custody, &source, ModelAccess::ChronoaiManaged, updated,
    );
    proof {
        use cma_sandbox_domain::sandbox::launch_recovery::rules::{
            launch_initial_credential_rule, launch_replay_route_rule, launch_settled_credential_rule,
        };
        assert(launch_replay_route_rule(SandboxStatus::Provisioning, Some(lease), 0, LaunchRepairReplay::Provisioning));
        assert(launch_replay_route_rule(SandboxStatus::Active, Some(lease), 0, LaunchRepairReplay::Settled));
        assert(launch_initial_credential_rule(custody, ModelAccess::ChronoaiManaged, true));
        assert(launch_settled_credential_rule(custody, None));
    }
    assert(pending && !active); // checks launch_replay_custody_rule with launch_recovery_client::check_launch_replay_custody in launch_recovery_cases::launch_replay_checks_selected_authority
}

pub fn check_launch_repair_change(
    origin: &SandboxOrigin, permit: LaunchRepairPermit, requested: String, lease: ActiveOpLease,
)
    requires
        sandbox_origin_identity(origin) == (1, "a"@),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(requested@), Some(12)),
        lease_facts(&lease).5 == 5_100,
        cma_sandbox_domain::lease::lease_successor_rule(
            None, lease_facts(&lease).0, cma_sandbox_domain::lease::MajorOpKind::ProvisionSandbox,
            lease_facts(&lease).4, 100, Some(lease),
        ),
{
    proof {
        reveal_strlit("a");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
    }
    let change = plan_launch_repair(origin, "a", Some(permit), requested.clone(), None, lease.copy_exact(), 7);
    assert(change is Ok && change->Ok_0.revision == 8 && change->Ok_0.attempts == 0); // checks launch_repair_change_rule with launch_recovery_client::check_launch_repair_change in launch_recovery_cases::launch_repair_plan_preserves_refusal_order
    assert(change->Ok_0.ready_at@ == requested@ && change->Ok_0.updated_at@ == requested@);
    let full = plan_launch_repair(origin, "a", Some(permit), requested, None, lease, u64::MAX);
    assert(full is Err);
}

pub fn check_launch_initial_lifecycle(
    state: &InitialLifecycle<
        '_,
        (), (), (), (), (), (),
        (), (), (), (), (), (),
        (), (), (), (), (),
    >,
)
    requires
        state.runtime is Some, state.runtime->Some_0.provision_generation == Some(state.high_water),
        state.next_authority == 1,
        state.checkpoint_epoch == 0,
        state.rotations == 0,
        !state.settled_rollback_update,
        !state.unpublished_recovery_attempted,
        state.committed_revive_failure is None,
        state.suspended_runtime is None,
        state.retirement_archive is None,
        state.interruption is None,
        state.home_recovery is None,
        state.home_restore is None,
        state.superseded_homes@.len() == 0,
        state.runtime_provision is None,
        state.failed_provision is None,
        state.checkpoint_capture is None,
        state.background_checkpoint is None,
        state.latest is None,
        state.previous is None,
        state.runtime_update is None,
        state.pending_followup_update is None,
        state.runtime_image_origin is None,
        state.retained_startup_policy is None,
        state.custom_runtime is None,
        state.runtime_migration_admission is None,
        state.unpublished_recovery is None,
        state.checkpoint_capture_completed_at is None,
        state.rotated_at is None,
        state.paused_notice is None,
        state.rollback_image is None,
        state.trigger_machine_image is None,
        state.retired_at is None,
        state.purge_after is None,
        state.owner_slot_released,
{
    let accepted = initial_lifecycle_matches(state);
    assert(!accepted); // checks launch_initial_lifecycle_rule with launch_recovery_client::check_launch_initial_lifecycle in launch_recovery_cases::launch_recovery_checks_the_entire_initial_frame
}

pub fn check_launch_replay_start(
    state: &InitialLifecycle<
        '_,
        (), (), (), (), (), (),
        (), (), (), (), (), (),
        (), (), (), (), (),
    >,
)
    requires
        state.runtime is Some, state.runtime->Some_0.provision_generation == Some(state.high_water),
        state.next_authority == 1,
        state.checkpoint_epoch == 0,
        state.rotations == 0,
        !state.settled_rollback_update,
        !state.unpublished_recovery_attempted,
        state.committed_revive_failure is None,
        state.suspended_runtime is None,
        state.retirement_archive is None,
        state.interruption is None,
        state.home_recovery is None,
        state.home_restore is None,
        state.superseded_homes@.len() == 0,
        state.runtime_provision is None,
        state.failed_provision is None,
        state.checkpoint_capture is None,
        state.background_checkpoint is None,
        state.latest is None,
        state.previous is None,
        state.runtime_update is None,
        state.pending_followup_update is None,
        state.runtime_image_origin is None,
        state.retained_startup_policy is None,
        state.custom_runtime is None,
        state.runtime_migration_admission is None,
        state.unpublished_recovery is None,
        state.checkpoint_capture_completed_at is None,
        state.rotated_at is None,
        state.paused_notice is None,
        state.rollback_image is None,
        state.trigger_machine_image is None,
        state.retired_at is None,
        state.purge_after is None,
        state.owner_slot_released,
{
    let accepted = state.begin_replay();
    assert(accepted is None); // checks launch_replay_start_rule with launch_recovery_client::check_launch_replay_start in launch_recovery_cases::launch_recovery_checks_the_entire_initial_frame
}

pub fn check_launch_runtime_details(runtime: &RuntimeBinding, updated: &str)
    requires
        runtime.runtime_id@ == "a"@,
        runtime.runtime_version@ == "a"@,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(runtime.bound_at@), Some(2)),
        cma_types::clock::utc_text_result(updated, Some(2)),
{
    proof {
        reveal_strlit("a");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
    }
    let valid = Some(ProvisioningExecution {
        command_timeout_seconds: 30, total_timeout_seconds: 90, clone_depth: 1,
    });
    let invalid = Some(ProvisioningExecution {
        command_timeout_seconds: 30, total_timeout_seconds: 90, clone_depth: 0,
    });
    let accepted = launch_runtime_details_match(runtime, valid, updated);
    let rejected = launch_runtime_details_match(runtime, invalid, updated);
    let missing = launch_runtime_details_match(runtime, None, updated);
    assert(accepted && !rejected && !missing); // checks launch_runtime_details_rule with launch_recovery_client::check_launch_runtime_details in launch_recovery_cases::launch_recovery_checks_runtime_execution
}

pub fn check_launch_failure_admission(failure: &Option<TypedFailure>, services: &[ServiceId])
    requires
        failure is Some, failure->Some_0.class@ == "service_not_granted"@,
        failure->Some_0.detail@ == "a"@, services@.len() == 1, services@[0].0@ == "a"@,
{
    proof {
        reveal_strlit("service_not_granted");
        reveal_strlit("a");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
    }
    let failed = launch_failure_is_eligible(SandboxStatus::Failed, failure, services);
    let active = launch_failure_is_eligible(SandboxStatus::Active, failure, services);
    assert(failed && !active); // checks launch_failure_admission_rule with launch_recovery_client::check_launch_failure_admission in launch_recovery_cases::launch_recovery_binds_one_exact_service
}

pub fn check_launch_repair_work(runtime: LaunchRuntimeReady, work: LaunchWorkObservation, custody: LaunchCredentialSnapshot)
    requires
        cma_types::clock::utc_text_result(work.ready_at, Some(1)), work.attempts == 0,
        work.operation is None, work.worker is None, work.next_fence == 0,
        custody.reaches@.len() > 0, custody.generation == 0, !custody.delivered,
        custody.pending is None, custody.current is None, custody.revocations@.len() == 0,
        custody.sign_in is NotRequired,
{
    let accepted = launch_repair_work_matches(Some(runtime), work, custody, ModelAccess::ChronoaiManaged);
    assert(accepted is Some); // checks launch_repair_work_rule with launch_recovery_client::check_launch_repair_work in launch_recovery_cases::launch_repair_requires_quiescent_work
}

pub fn check_launch_replay_admission(
    runtime: LaunchRuntimeReady, work: LaunchWorkObservation, custody: LaunchCredentialSnapshot,
)
    requires
        cma_types::clock::utc_text_result(work.ready_at, Some(1)), work.attempts == 0,
        work.operation is Some, work.operation->Some_0.kind is ProvisionSandbox,
        work.operation->Some_0.phase is Executing, work.worker is None, work.next_fence == 0,
        custody.reaches@.len() > 0, custody.generation == 0, !custody.delivered,
        custody.pending is None, custody.current is None, custody.revocations@.len() == 0,
        custody.sign_in is NotRequired,
{
    let accepted = launch_replay_is_admitted(
        Some(runtime), work, SandboxStatus::Provisioning, custody, &SandboxCredentialSource::Managed,
        ModelAccess::ChronoaiManaged,
    );
    assert(!accepted); // checks launch_replay_admission_rule with launch_recovery_client::check_launch_replay_admission in launch_recovery_cases::launch_replay_checks_selected_authority
}

pub fn check_launch_runtime_candidate(runtime: &RuntimeBinding)
    requires runtime.provision_generation == Some(4), runtime.boot_id is None,
{
    let selected = launch_runtime_candidate(Some(LaunchRuntimeStart { runtime, high_water: 4 }), Some(&1u64), Some(&2u64));
    assert(selected is None); // checks launch_runtime_candidate_rule with launch_recovery_client::check_launch_runtime_candidate in launch_recovery_cases::launch_runtime_needs_the_original_home_and_attachment
}

pub fn check_launch_scoped_home() {
    let scoped = launch_scoped_home(Ok(()), Some(&1u64));
    let missing = launch_scoped_home::<u64>(Ok(()), None);
    assert(scoped && !missing); // checks launch_scoped_home_rule with launch_recovery_client::check_launch_scoped_home in launch_recovery_cases::launch_runtime_needs_the_original_home_and_attachment
}

pub fn check_launch_checked_runtime(runtime: &RuntimeBinding, updated: &str)
    requires
        runtime.runtime_id@ == "a"@, runtime.runtime_version@ == "a"@,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(runtime.bound_at@), Some(2)),
        cma_types::clock::utc_text_result(updated, Some(2)),
{
    proof {
        reveal_strlit("a");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
    }
    let execution = Some(ProvisioningExecution {
        command_timeout_seconds: 30, total_timeout_seconds: 90, clone_depth: 1,
    });
    let absent = launch_checked_runtime::<u64>(Err(1), runtime, execution, updated);
    let valid = launch_checked_runtime::<u64>(Ok(Ok(String::new())), runtime, execution, updated);
    assert(absent is None && valid is Some && launch_ready_runtime(valid->Some_0, runtime, updated)); // checks launch_checked_runtime_rule with launch_recovery_client::check_launch_checked_runtime in launch_recovery_cases::launch_runtime_needs_the_original_home_and_attachment
}

pub fn check_launch_publication(candidate: u64) {
    let refused = validated_launch_candidate(candidate, Err(SandboxModelError::InvalidValue { field: "sandbox.name" }));
    let accepted = validated_launch_candidate(candidate, Ok(()));
    assert(refused is Err && accepted == Ok(candidate)); // checks launch_publication_rule with launch_recovery_client::check_launch_publication in launch_recovery_cases::launch_repair_publishes_only_a_valid_candidate
    assert(refused == Err(SandboxModelError::InvalidValue { field: "sandbox.name" }));
}

pub fn check_launch_install(change: LaunchRepairChange)
    requires change.attempts == 0, change.status is Provisioning,
{
    let mut revision = 0;
    let mut status = SandboxStatus::Failed;
    let mut failure = None;
    let mut updated_at = String::new();
    let mut ready_at = String::new();
    let mut attempts = 8;
    let mut worker = None;
    let mut operation = None;
    install_launch_change(
        change, &mut revision, &mut status, &mut failure, &mut updated_at,
        &mut ready_at, &mut attempts, &mut worker, &mut operation,
    );
    assert(attempts == 0 && status is Provisioning && operation is Some); // checks launch_install_rule with launch_recovery_client::check_launch_install in launch_recovery_cases::launch_repair_plan_preserves_refusal_order
}

pub fn check_launch_repair_start(
    state: &InitialLifecycle<
        '_,
        (), (), (), (), (), (),
        (), (), (), (), (), (),
        (), (), (), (), (),
    >,
)
    requires
        state.runtime is Some, state.runtime->Some_0.provision_generation == Some(state.high_water),
        state.next_authority == 1,
        state.checkpoint_epoch == 0,
        state.rotations == 0,
        !state.settled_rollback_update,
        !state.unpublished_recovery_attempted,
        state.committed_revive_failure is None,
        state.suspended_runtime is None,
        state.retirement_archive is None,
        state.interruption is None,
        state.home_recovery is None,
        state.home_restore is None,
        state.superseded_homes@.len() == 0,
        state.runtime_provision is None,
        state.failed_provision is None,
        state.checkpoint_capture is None,
        state.background_checkpoint is None,
        state.latest is None,
        state.previous is None,
        state.runtime_update is None,
        state.pending_followup_update is None,
        state.runtime_image_origin is None,
        state.retained_startup_policy is None,
        state.custom_runtime is None,
        state.runtime_migration_admission is None,
        state.unpublished_recovery is None,
        state.checkpoint_capture_completed_at is None,
        state.rotated_at is None,
        state.paused_notice is None,
        state.rollback_image is None,
        state.trigger_machine_image is None,
        state.retired_at is None,
        state.purge_after is None,
        !state.owner_slot_released,
{
    let selected = state.begin_repair(SandboxStatus::Active, &None, &[]);
    assert(selected is None); // checks launch_repair_start_rule with launch_recovery_client::check_launch_repair_start in launch_recovery_cases::launch_recovery_checks_the_entire_initial_frame
}

}
