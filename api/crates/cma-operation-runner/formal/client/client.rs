use cma_operation_runner::claim::*;
use cma_operation_runner::writer::*;
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
use vstd::prelude::*;

verus! {

pub fn check_workspace_probe() {
    let present = WorkspaceProbe {
        operation_present: true,
        preparing: true,
        resolved_commit_present: false,
        prepare_recovery_present: false,
        attempts: 0,
        custody: ProbeCustody::Mongo { staged_work_fence: 1, binding_matches: Some(false) },
    };
    let mismatched = workspace_probe(present);
    assert(mismatched is Decline); // checks workspace_probe_result with check_workspace_probe in probe_checks_first_preparation_and_binding_before_decode

    let undecoded = workspace_probe(WorkspaceProbe {
        custody: ProbeCustody::Mongo { staged_work_fence: 7, binding_matches: None },
        ..present
    });
    assert(undecoded is Decode);
    let absent = workspace_probe(WorkspaceProbe {
        operation_present: false,
        custody: ProbeCustody::Memory { work_lease_present: false, next_work_fence: 1 },
        ..present
    });
    assert(absent is Start);
}

pub fn check_workspace_claim() {
    let input = WorkspaceClaim {
        expected_kind: true,
        incumbent_holder: "workspace-admission",
        requesting_holder: "worker",
        lease_until_ms: 7000,
        now_ms: 7000,
        custody: ClaimCustody::MongoUnbound {
            executing: true, admitted_fence_present: true, deadline_at_ms: 187000, budget_ms: 180000,
        },
    };
    proof {
        reveal_strlit("workspace-admission");
        reveal_strlit("worker");
    }
    let present_origin = workspace_claim(input);
    assert(present_origin is Decline); // checks workspace_claim_result with check_workspace_claim in claim_checks_store_policy_and_canonical_admission

    let admitted = workspace_claim(WorkspaceClaim {
        custody: ClaimCustody::MongoUnbound {
            executing: true, admitted_fence_present: false, deadline_at_ms: 187000, budget_ms: 180000,
        },
        ..input
    });
    assert(admitted is Transfer);
    let live_same = WorkspaceClaim { now_ms: 6999, requesting_holder: input.incumbent_holder, ..input };
    let memory = workspace_claim(WorkspaceClaim { custody: ClaimCustody::Memory, ..live_same });
    assert(memory is Resume);
    let mongo = workspace_claim(WorkspaceClaim { custody: ClaimCustody::MongoBound, ..live_same });
    assert(mongo is Decline);
    let overflow = workspace_claim(WorkspaceClaim {
        lease_until_ms: i64::MIN,
        custody: ClaimCustody::MongoUnbound {
            executing: true, admitted_fence_present: false, deadline_at_ms: i64::MAX, budget_ms: 180000,
        },
        ..input
    });
    assert(overflow is Decline);
}


pub fn check_parent() {
    let denied = parent_allows_claim(ParentSnapshot {
        owner_matches: true, create_owns_workspace: false, archive_pending: false,
        capturing: false, deferred: true, bootstrap_ready: true, status: SandboxStatus::Rotating,
    });
    assert(!denied); // checks parent_result with check_parent in writer::parent_page_and_binding_checks_refuse_before_a_write_or_decode
}

pub fn check_binding() {
    let result = binding(true, None);
    assert(result == Some(false)); // checks binding_result with check_binding in writer::parent_page_and_binding_checks_refuse_before_a_write_or_decode
}

pub fn check_applied() {
    let result = applied(2, Some(1));
    assert(!result); // checks applied_result with check_applied in writer::write_results_preserve_errors_and_both_expiries
}

pub fn check_grant() {
    let result = grant(Commit::Unknown(41u8));
    assert(result == Grant::Unavailable(41u8)); // checks grant_result with check_grant in writer::write_results_preserve_errors_and_both_expiries
}

pub fn check_page() {
    let result = page(0, 200, true, false, true);
    assert(result is Invalid); // checks page_result with check_page in writer::parent_page_and_binding_checks_refuse_before_a_write_or_decode
}

pub fn check_continuation() {
    let result = continuation(200, 200);
    assert(result); // checks continuation_result with check_continuation in writer::parent_page_and_binding_checks_refuse_before_a_write_or_decode
}

pub fn check_live() {
    let result = live(10, 11, 10, "first", "first", true);
    assert(!result); // checks live_result with check_live in writer::publication_uses_current_write_authority_but_permits_renewal
}

pub fn check_authority(current: &ActiveOpLease, supplied: &ActiveOpLease, origin: u64)
    requires lease_facts(current).2 != lease_facts(supplied).2
{
    let result = authority(current, supplied, origin);
    assert(!result); // checks authority_result with check_authority in writer::publication_uses_current_write_authority_but_permits_renewal
}

pub fn check_creation(id: String, member: String, next: String)
    requires id@.len() > 0, member@.len() > 0, next@.len() > 0, member@ != next@
{
    let original = ActiveOpLease::successor(None, id, MajorOpKind::CreateWorkspace, member, 1000);
    assert(original is Some);
    if let Some(lease) = original {
        let result = plan_creation(
            CreationSnapshot::Existing { lease: &lease, custody: ObservedCustody::Mongo { binding_matches: Some(true), origin_key_present: false } },
            ClaimRequest { holder: next, now_ms: 6000 },
        );
        assert(result is Replace); // checks creation_result with check_creation in writer::creation_keeps_original_identity_on_transfer_and_uses_exact_live_policy
        if let LeasePlan::Replace(taken) = result {
            assert(lease_facts(&taken).2 == 2 && lease_facts(&taken).3 == Some(1u64));
            assert(lease_facts(&taken).6 == 181000);
        }
    }
}

pub fn check_removal(lease: &ActiveOpLease, successor_id: String, holder: String, now_ms: i64)
    requires lease_facts(lease).1 is RemoveWorkspace
{
    let result = plan_removal(
        RemovalSnapshot {
            workspace_status: WorkspaceStatus::Removing,
            lease, custody: ObservedCustody::Mongo { binding_matches: Some(true), origin_key_present: false },
            target_present: true, valid_removal: true, successor_id,
        },
        ClaimRequest { holder, now_ms },
    );
    assert(!(result is Restart)); // checks removal_result with check_removal in writer::removal_restart_changes_origin_only_when_no_target_was_pinned
}

pub fn check_revision() {
    let result = next_revision(u64::MAX);
    assert(result is None); // checks revision_result with check_revision in writer::write_results_preserve_errors_and_both_expiries
}

pub fn check_publication_parent() {
    let result = publication_parent_matches(
        PublicationParent { revision: 7, status: SandboxStatus::Active, key_generation: 1, lease: None },
        PublicationParent { revision: 7, status: SandboxStatus::Active, key_generation: 2, lease: None },
    );
    assert(!result); // checks publication_parent_result with check_publication_parent in writer::publication_uses_current_write_authority_but_permits_renewal
}

pub fn check_publication_target() {
    let result = publication_target_matches(
        Some(PublicationTarget { runtime: "runtime", generation: 1, boot: "boot", home: "home" }),
        PublicationTarget { runtime: "runtime", generation: 2, boot: "boot", home: "home" },
    );
    assert(!result); // checks publication_target_result with check_publication_target in writer::publication_uses_current_write_authority_but_permits_renewal
}

pub fn check_numbered_binding(lease: &ActiveOpLease) {
    let result = numbered_binding(17, lease);
    assert(result.work_fence == 17 && result.write_fence == lease_facts(lease).2); // checks numbered_binding_result with check_numbered_binding in writer::write_results_preserve_errors_and_both_expiries
}
pub fn check_expiry_choice() {
    let requested = [2u8, 4u8];
    let numbered = [2u8, 3u8];
    let result = numbered_expiry_first(&requested, &numbered);
    assert(result); // checks expiry_choice_result with check_expiry_choice in writer::write_results_preserve_errors_and_both_expiries
}

pub fn check_expiry(requested: String, numbered: String)
    requires lexically_before(vstd::utf8::encode_utf8(numbered@), vstd::utf8::encode_utf8(requested@)), requested@ != numbered@
{
    let ghost earliest = numbered@;
    let result = cap_expiry(requested, numbered);
    assert(result@ == earliest); // checks expiry_result with check_expiry in writer::write_results_preserve_errors_and_both_expiries
}

pub fn check_paired(lease: &ActiveOpLease, requested: String, numbered: String)
    requires lexically_before(vstd::utf8::encode_utf8(numbered@), vstd::utf8::encode_utf8(requested@)), requested@ != numbered@
{
    let ghost earliest = numbered@;
    let result = paired_write(lease, 17, requested, numbered);
    assert(result.numbered == lease && result.binding.work_fence == 17 && result.ordinary_expiry@ == earliest); // checks paired_result with check_paired in writer::write_results_preserve_errors_and_both_expiries
}

pub fn check_observed_action(lease: &ActiveOpLease, holder: String, now_ms: i64) {
    let result = observed_action(
        lease,
        MajorOpKind::CreateWorkspace,
        ObservedCustody::Mongo { binding_matches: Some(false), origin_key_present: false },
        &ClaimRequest { holder, now_ms },
    );
    assert(result is Decline); // checks observed_action_result with check_observed_action in writer::creation_keeps_original_identity_on_transfer_and_uses_exact_live_policy
}

pub fn check_schedule(now: &str, until: &str)
    requires lexically_before(vstd::utf8::encode_utf8(now@), vstd::utf8::encode_utf8(until@))
{
    let schedule = WorkSchedule { status: WorkspaceStatus::Preparing, ready_at: now, lease_until: Some(until) };
    let result = due(schedule, now);
    assert(!result); // checks due_result with check_schedule in writer::ordinary_claim_checks_due_work_before_the_fence_limit
}

pub fn check_ordinary() {
    let result = ordinary_write(u64::MAX, true, "1", "2");
    assert(result is InvalidLease); // checks ordinary_result with check_ordinary in writer::ordinary_claim_checks_due_work_before_the_fence_limit
}

}
