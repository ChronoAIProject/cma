use cma_core_store::agent_lifecycle_operations::writes::rules::{quota_guard, release_claim, repository_guard, sandbox_bind_guard, ClaimEnd, RepositoryField, RepositoryPin};
use vstd::prelude::*;

verus! {

fn lifecycle_release_keeps_only_the_selected_values() {
    let retry = release_claim(ClaimEnd::<u8>::Retry(5_000));
    let connection = release_claim(ClaimEnd::Connection(7u8));
    let done = release_claim(ClaimEnd::Success("agent", 9u8));
    assert(retry.retry_ms == Some(5_000) && retry.connection is None && connection.connection == Some(7u8) && connection.retry_ms == Some(30_000) && done.retry_ms is None && done.receipt == Some(9u8)); // checks lifecycle_claim_release_rule with lifecycle_claim_release_client::lifecycle_release_keeps_only_the_selected_values in lifecycle_writes::an_operation_waits_for_its_connection_without_a_claim
}

fn a_quota_retry_excludes_both_allocated_children() {
    let absent = quota_guard(None);
    let present = quota_guard(Some(3));
    assert(absent.previous is None && present.previous == Some(3) && absent.unallocated@[1]@ == "agent_id"@); // checks lifecycle_quota_guard_rule with lifecycle_claim_release_client::a_quota_retry_excludes_both_allocated_children in lifecycle_writes::a_quota_refusal_is_retried_twice
}

fn a_sandbox_binding_excludes_an_array() {
    let guard = sandbox_bind_guard("sandbox");
    assert(guard.refused_type@ == "array"@ && guard.required_absence@ == "canary_admission"@ && guard.id@ == "sandbox"@); // checks lifecycle_sandbox_bind_rule with lifecycle_claim_release_client::a_sandbox_binding_excludes_an_array in lifecycle_writes::a_sandbox_is_bound_once
}

fn a_public_repository_pin_excludes_private_access() {
    let public = repository_guard(RepositoryPin::Public(7u8));
    let access = repository_guard(RepositoryPin::Access { owner: "own", commit: "commit", pin: 9u8 });
    let commit = repository_guard(RepositoryPin::<u8>::Commit("commit"));
    assert(public@[3] == Some(RepositoryField::NoAccess) && public@[4] == Some(RepositoryField::Public(7)) && access@[3] == Some(RepositoryField::Access(9)) && commit@[0] == Some(RepositoryField::Unallocated)); // checks lifecycle_repository_guard_rule with lifecycle_claim_release_client::a_public_repository_pin_excludes_private_access in lifecycle_writes::each_pin_is_written_once_before_an_allocation
}

}
