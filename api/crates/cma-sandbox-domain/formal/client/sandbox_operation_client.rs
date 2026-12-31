use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::sandbox_operation::{cancel_retained_operation, begin_lifecycle_write, finish_lifecycle_write, LifecycleClaimStart, lifecycle_start_fields, lifecycle_binding_matches, plan_lifecycle_retry, numbered_lease_header_valid, numbered_home_ready, hydrate_operation, in_flight_lease, lifecycle_authorizes, lifecycle_claim, operation_owns_work};
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_sandbox_operation(status: SandboxStatus, kind: MajorOpKind) {
    let holds = operation_owns_work(status, kind);
    let settled = operation_owns_work(SandboxStatus::Active, MajorOpKind::UpdateSandboxImage);
    assert(!settled); // checks sandbox_operation_owns_work with sandbox_operation_client::check_sandbox_operation in sandbox_operation::only_current_lifecycle_keeps_the_matching_operation
    assert(holds ==> !(status is Active || status is Paused || status is Failed || status is Retired));
    let provision = operation_owns_work(SandboxStatus::Provisioning, MajorOpKind::ClaimPreparedSandbox);
    let revive = operation_owns_work(SandboxStatus::Reviving, MajorOpKind::ReviveSandbox);
    let wrong = operation_owns_work(SandboxStatus::Reviving, MajorOpKind::UpdateSandboxImage);
    assert(provision && revive && !wrong);
}

pub fn check_retained_operation(lease: &ActiveOpLease)
    requires lease_facts(lease).1 is PauseSandbox,
{
    let active = in_flight_lease(SandboxStatus::Pausing, Some(lease));
    let settled = in_flight_lease(SandboxStatus::Paused, Some(lease));
    assert(active == Some(lease) && settled is None); // checks retained_operation_rule with sandbox_operation_client::check_retained_operation in sandbox_operation::retained_custody_checks_the_actual_lease
}

pub fn check_hydrate_operation(lease: &ActiveOpLease) {
    let fault = Some((3, "fault"));
    let matched = hydrate_operation(Some(lease), Some(lease.copy_exact()), fault);
    let removed = hydrate_operation(Some(lease), None, fault);
    assert(matched.1 == fault && removed.1 is None); // checks hydrate_operation_rule with sandbox_operation_client::check_hydrate_operation in sandbox_operation::retained_custody_checks_the_actual_lease
}

pub fn check_lifecycle_claim(lease: &ActiveOpLease)
    requires lease_facts(lease).1 is PauseSandbox, lease_facts(lease).7 is Executing,
{
    let selected = lifecycle_claim(SandboxStatus::Pausing, Some(lease));
    assert(selected == Some(lease)); // checks lifecycle_claim_rule with sandbox_operation_client::check_lifecycle_claim in sandbox_operation::retained_custody_checks_the_actual_lease
}

pub fn check_lifecycle_authority(lease: &ActiveOpLease, holder: &str)
    requires lease_facts(lease).1 is PauseSandbox, lease_facts(lease).7 is Executing,
        lease_facts(lease).4 == holder@, lease_facts(lease).2 == 4,
{
    let exact = lifecycle_authorizes(SandboxStatus::Pausing, Some(lease), holder, 4);
    let stale = lifecycle_authorizes(SandboxStatus::Pausing, Some(lease), holder, 3);
    assert(exact && !stale); // checks lifecycle_authority_rule with sandbox_operation_client::check_lifecycle_authority in sandbox_operation::retained_custody_checks_the_actual_lease
}

pub fn check_numbered_lease_header(lease: &ActiveOpLease)
    requires
        lease_facts(lease).0 == "a"@,
        lease_facts(lease).4 == "a"@,
        lease_facts(lease).2 == 1, lease_facts(lease).3 is None,
        lease_facts(lease).5 == 10, lease_facts(lease).6 == 20,
{
    proof {
        reveal_strlit("a");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
    }
    let admitted = numbered_lease_header_valid(lease);
    assert(admitted); // checks numbered_lease_header_rule with sandbox_operation_client::check_numbered_lease_header in sandbox_operation::numbered_lifecycle_requires_retained_home
}

pub fn check_numbered_home_ready() {
    let no_recovery = numbered_home_ready::<u64, u64>(SandboxStatus::Reviving, Some(&1), None);
    let rotating = numbered_home_ready::<u64, u64>(SandboxStatus::Rotating, Some(&1), None);
    let absent = numbered_home_ready::<u64, u64>(SandboxStatus::Rotating, None, None);
    assert(!no_recovery && rotating && !absent); // checks numbered_home_ready_rule with sandbox_operation_client::check_numbered_home_ready in sandbox_operation::numbered_lifecycle_requires_retained_home
}

pub fn check_lifecycle_runtime_binding(binding: &RuntimeBinding, at: &str)
    requires
        binding.boot_id is None,
        binding.runtime_id@ == "a"@, binding.runtime_version@ == "a"@,
        binding.bound_at@ == at@, cma_types::clock::utc_text_result(at, Some(2)),
{
    proof {
        reveal_strlit("a");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
    }
    let valid = lifecycle_binding_matches(binding, at);
    assert(valid); // checks lifecycle_runtime_binding_rule with sandbox_operation_client::check_lifecycle_runtime_binding in sandbox_operation::lifecycle_binding_and_retry_keep_original_authority
}

pub fn check_lifecycle_retry(
    lease: &ActiveOpLease, holder: &str, ready: String, at: String,
)
    requires
        lease_facts(lease).1 is PauseSandbox, lease_facts(lease).7 is Executing,
        lease_facts(lease).4 == holder@, lease_facts(lease).2 == 4,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(ready@), Some(2)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(at@), Some(1)),
{
    let retry = plan_lifecycle_retry(SandboxStatus::Pausing, Some(lease), holder, 4, ready, at, 7, 9);
    assert(retry is Some && retry->Some_0.attempts == 8 && retry->Some_0.revision == 10); // checks lifecycle_retry_rule with sandbox_operation_client::check_lifecycle_retry in sandbox_operation::lifecycle_binding_and_retry_keep_original_authority
}

pub fn check_lifecycle_claim_start(
    lease: &ActiveOpLease, holder: &str, ready: String, at: String,
)
    requires
        lease_facts(lease).1 is PauseSandbox, lease_facts(lease).7 is Executing,
        lease_facts(lease).4 == holder@, lease_facts(lease).2 == 4,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(ready@), Some(2)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(at@), Some(1)),
{
    let start = begin_lifecycle_write(SandboxStatus::Pausing, Some(lease), holder, 4, 9, ready, at);
    assert(start is Some && lifecycle_start_fields(start->Some_0).2 == 10); // checks lifecycle_claim_start_rule with sandbox_operation_client::check_lifecycle_claim_start in sandbox_operation::lifecycle_write_refuses_changed_custody_and_revision
}

pub fn check_lifecycle_claim_finish(start: LifecycleClaimStart, lease: &ActiveOpLease)
    requires
        lease_facts(&lifecycle_start_fields(start).0) == lease_facts(lease),
        lifecycle_start_fields(start).1 == 9, lifecycle_start_fields(start).2 == 10,
        lease_facts(lease).1 is PauseSandbox,
{
    let update = finish_lifecycle_write(start, SandboxStatus::Paused, Some(lease), 10);
    assert(update is Some && update->Some_0.schedule is Settle && update->Some_0.revision == 10); // checks lifecycle_claim_finish_rule with sandbox_operation_client::check_lifecycle_claim_finish in sandbox_operation::lifecycle_write_refuses_changed_custody_and_revision
}

pub fn check_lifecycle_cancel() {
    let mut failed = Some(1u64);
    let mut unpublished = Some(2u64);
    let mut attempted = true;
    let mut recovery = Some(3u64);
    let mut provision = Some(4u64);
    let mut notice = Some(String::new());
    cancel_retained_operation(
        &mut failed, &mut unpublished, &mut attempted, &mut recovery, &mut provision, &mut notice,
    );
    assert(!attempted && failed is None && unpublished is None && recovery is None && provision is None && notice is None); // checks lifecycle_cancel_rule with sandbox_operation_client::check_lifecycle_cancel in sandbox_operation::cancellation_clears_exact_lifecycle_fields
}

}
