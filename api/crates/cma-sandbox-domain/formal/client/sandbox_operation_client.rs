use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::sandbox_operation::{
    operation_owns_work, provider_plan_bytes, provider_plan_inputs, provider_plan_matches,
    provider_plan_object,
};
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

pub fn check_provider_plan_object() {
    let nonempty = provider_plan_object(Some(1));
    let empty = provider_plan_object(Some(0));
    assert(nonempty && !empty); // checks provider_plan_object_rule with sandbox_operation_client::check_provider_plan_object in sandbox_operation::provider_plan_requires_object_size_and_native_quiescence
}

pub fn check_provider_plan_bytes(bytes: &[u8])
    requires bytes@.len() == 65536,
{
    let exact = provider_plan_bytes(bytes);
    assert(exact); // checks provider_plan_bytes_rule with sandbox_operation_client::check_provider_plan_bytes in sandbox_operation::provider_plan_requires_object_size_and_native_quiescence
}

pub fn check_provider_plan_inputs(plan: &u64, expected: &str) {
    let requested = provider_plan_inputs(true, plan, expected);
    let skipped = provider_plan_inputs(false, plan, expected);
    assert(requested == Some((plan, expected)) && skipped is None); // checks provider_plan_inputs_rule with sandbox_operation_client::check_provider_plan_inputs in sandbox_operation::provider_plan_requires_object_size_and_native_quiescence
}

pub fn check_provider_plan_matches(computed: &str, stored: &str)
    requires computed@ != stored@,
{
    let different = provider_plan_matches(computed, stored);
    assert(!different); // checks provider_plan_matches_rule with sandbox_operation_client::check_provider_plan_matches in sandbox_operation::provider_plan_requires_object_size_and_native_quiescence
}

}
