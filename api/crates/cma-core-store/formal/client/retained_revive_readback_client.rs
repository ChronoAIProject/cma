use cma_core_store::retained_provider_readback::revive_readback_rules::{stored_target_rule, retained_row_binding};
use cma_core_store::retained_provider_readback::revive_readback_rules::retained_row_counters_current;
use cma_core_store::retained_provider_readback::rules::retained_comparison_single_answer;
use cma_core_store::retained_provider_readback::revive_readback_rules::{
    compared_lease, retained_custody, retained_read_guard, retained_row_matches, retained_target, stored_target_matches,
    RetainedCustody, RetainedReadGuard, RetainedTarget,
};
use cma_core_store::retained_provider_readback::rules::StoredCounter;
use cma_operation_runner::fenced_timeout::{OperationResource, QuiescenceTarget};
use cma_sandbox_domain::lease::{lease_renews_rule, ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;

verus! {
    pub fn only_the_named_operation_is_read(
        resource: &OperationResource, observed: MajorOpKind, requested: MajorOpKind, phase: OpExecPhase,
    ) {
        let actual = retained_read_guard(resource, observed, requested, phase);
        let sandbox = OperationResource::Sandbox;
        let live = retained_read_guard(&sandbox, MajorOpKind::PauseSandbox, MajorOpKind::PauseSandbox, OpExecPhase::Executing);
        let rollback = retained_read_guard(&sandbox, MajorOpKind::ReviveSandbox, MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback);
        let wrong_kind = retained_read_guard(&sandbox, MajorOpKind::PauseSandbox, MajorOpKind::ReviveSandbox, OpExecPhase::Executing);
        let agent = OperationResource::Agent("agent-a".to_owned());
        let wrong_resource = retained_read_guard(&agent, MajorOpKind::PauseSandbox, MajorOpKind::PauseSandbox, OpExecPhase::Executing);
        let ghost expected = resource is Sandbox && observed as u8 == requested as u8;
        assert((actual is Refused) == !expected && (actual is BeforeDeadline) == (expected && phase is Executing) && (actual is PhaseOnly) == (expected && phase is FencingRollback) && live is BeforeDeadline && rollback is PhaseOnly && wrong_kind is Refused && wrong_resource is Refused); // checks retained_read_guard_rule with retained_revive_readback_client::only_the_named_operation_is_read in retained_revive_readback::the_read_guard_requires_the_named_operation
    }

    pub fn only_executing_revive_reads_inputs(
        resource: &OperationResource, kind: MajorOpKind, phase: OpExecPhase,
    ) {
        use cma_core_store::retained_provider_readback::revive_readback_rules::revive_input_start_allowed;
        let read = revive_input_start_allowed(resource, kind, phase);
        let sandbox = OperationResource::Sandbox;
        let live = revive_input_start_allowed(&sandbox, MajorOpKind::ReviveSandbox, OpExecPhase::Executing);
        let rollback = revive_input_start_allowed(&sandbox, MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback);
        let pause = revive_input_start_allowed(&sandbox, MajorOpKind::PauseSandbox, OpExecPhase::Executing);
        let agent = OperationResource::Agent("agent-a".to_owned());
        let foreign = revive_input_start_allowed(&agent, MajorOpKind::ReviveSandbox, OpExecPhase::Executing);
        let ghost exact = read <==> (resource is Sandbox && kind is ReviveSandbox && phase is Executing);
        assert(exact && live && !rollback && !pause && !foreign); // checks revive_input_start_rule with retained_revive_readback_client::only_executing_revive_reads_inputs in retained_revive_readback::only_executing_sandbox_revive_reads_the_input_batch
    }

    pub fn revive_input_requires_the_admitted_generation(decoded: u64, admitted: u64) {
        use cma_core_store::retained_provider_readback::revive_readback_rules::revive_input_generation_matches;

        let actual = revive_input_generation_matches(decoded, admitted);
        let same = revive_input_generation_matches(7, 7);
        let older = revive_input_generation_matches(6, 7);
        let newer = revive_input_generation_matches(8, 7);
        assert(actual == (decoded == admitted) && same && !older && !newer); // checks revive_input_generation_rule with retained_revive_readback_client::revive_input_requires_the_admitted_generation in retained_revive_readback::revive_input_generation_is_exact
    }

    pub fn revive_requires_a_ready_worktree_for_the_roster_agent(
        status: cma_sandbox_domain::status::WorktreeStatus, assigned: Option<&str>, roster_agent: &str,
    ) {
        use cma_core_store::retained_provider_readback::revive_readback_rules::revive_worktree_assignment_matches;
        use cma_sandbox_domain::status::WorktreeStatus;

        let accepted = revive_worktree_assignment_matches(status, assigned, roster_agent);
        let exact = revive_worktree_assignment_matches(WorktreeStatus::Ready, Some("agent-a"), "agent-a");
        let foreign = revive_worktree_assignment_matches(WorktreeStatus::Ready, Some("agent-ab"), "agent-a");
        let missing = revive_worktree_assignment_matches(WorktreeStatus::Ready, None, "agent-a");
        let not_ready = revive_worktree_assignment_matches(WorktreeStatus::Creating, Some("agent-a"), "agent-a");
        let ghost expected = status is Ready && (assigned matches Some(agent) && agent@ == roster_agent@);
        assert(accepted == expected && exact && !foreign && !missing && !not_ready); // checks revive_worktree_assignment_rule with retained_revive_readback_client::revive_requires_a_ready_worktree_for_the_roster_agent in retained_revive_readback::revive_worktree_needs_current_agent_assignment
    }

    pub open spec fn target_routes(
        target: QuiescenceTarget, generation: u64, revive: Option<RetainedTarget>, pause: Option<RetainedTarget>,
    ) -> bool {
        match target {
            QuiescenceTarget::Allocation { allocation_id, claim, controller } => pause is None
                && (revive matches Some(RetainedTarget::Revive(kept))
                    && kept.allocation_id@ == allocation_id@ && kept.generation == generation
                    && (kept.claim is Some <==> claim is Some)
                    && (claim is Some ==> kept.claim->0.uid@ == claim->0.uid@
                        && kept.claim->0.resource_version@ == claim->0.resource_version@)
                    && (kept.controller_uid is Some <==> controller is Some)
                    && (controller is Some ==> kept.controller_uid->0@ == controller->0.uid@)),
            QuiescenceTarget::RetainedRuntime { runtime_id, boot_id, home_identity } => revive is None
                && (pause matches Some(RetainedTarget::Pause(kept))
                    && kept.runtime_id@ == runtime_id@ && kept.boot_id@ == boot_id@
                    && kept.home_identity@ == home_identity@ && kept.generation == generation),
            _ => revive is None && pause is None,
        }
    }

    pub fn a_target_belongs_to_one_operation(target: &QuiescenceTarget, generation: u64) {
        let revive = retained_target(MajorOpKind::ReviveSandbox, target, generation);
        let pause = retained_target(MajorOpKind::PauseSandbox, target, generation);
        let update = retained_target(MajorOpKind::UpdateSandboxImage, target, generation);
        let ghost exact = target_routes(*target, generation, revive, pause) && update is None;
        assert(exact); // checks retained_target_rule with retained_revive_readback_client::a_target_belongs_to_one_operation in retained_revive_readback::a_target_of_another_operation_reads_no_row
    }

    pub fn a_row_needs_the_requested_target(stored: u64, requested: u64) {
        let compared = stored_target_matches(Some(stored), requested,
            |recorded: u64, wanted: u64| -> (same: bool) ensures same == (recorded == wanted), { recorded == wanted });
        let unread = stored_target_matches(None::<u64>, requested,
            |_recorded: u64, _wanted: u64| -> (same: bool) requires false, { true });
        let ghost exact = compared == (stored == requested) && !unread;
        assert(exact); // checks stored_target_rule with retained_revive_readback_client::a_row_needs_the_requested_target in retained_revive_readback::a_row_needs_its_target_and_a_renewed_lease
    }

    pub fn a_row_needs_both_counters_and_target() {
        let exact = retained_row_matches(
            (StoredCounter::Missing, StoredCounter::Signed(7)), (0, 7), Some(3u64), 3,
            |a: u64, b: u64| -> (same: bool) ensures same == (a == b), { a == b });
        let wrong = retained_row_matches(
            (StoredCounter::Missing, StoredCounter::Signed(7)), (0, 7), Some(3u64), 4,
            |a: u64, b: u64| -> (same: bool) ensures same == (a == b), { a == b });
        let stale = retained_row_matches(
            (StoredCounter::Missing, StoredCounter::Signed(7)), (1, 7), Some(3u64), 3,
            |_a: u64, _b: u64| -> (same: bool) requires false, { true });
        let absent = retained_row_matches(
            (StoredCounter::Signed(2), StoredCounter::Signed(7)), (2, 7), None::<u64>, 3,
            |_a: u64, _b: u64| -> (same: bool) requires false, { true });
        assert(exact && !wrong && !stale && !absent); // checks retained_row_binding with retained_revive_readback_client::a_row_needs_both_counters_and_target in retained_revive_readback::a_retained_row_needs_both_counters_and_its_target
    }

    pub fn only_a_renewed_lease_keeps_its_row(current: &ActiveOpLease, admitted: &ActiveOpLease) {
        let settled = retained_custody(None, admitted);
        let read = retained_custody(Some(current), admitted);
        let ghost exact = settled is Missing && (match read {
            RetainedCustody::Held(lease) => lease == current && lease_renews_rule(admitted, current, true),
            RetainedCustody::Superseded => !lease_renews_rule(admitted, current, true),
            RetainedCustody::Missing => false,
        });
        assert(exact); // checks retained_custody_rule with retained_revive_readback_client::only_a_renewed_lease_keeps_its_row in retained_revive_readback::a_row_needs_its_target_and_a_renewed_lease
    }

    pub fn a_snapshot_takes_only_a_renewal(expected: &ActiveOpLease, current: &ActiveOpLease) {
        let compared = compared_lease(Some(expected), Some(current));
        let settled = compared_lease(Some(expected), None);
        let unleased = compared_lease(None, Some(current));
        let ghost exact = unleased is None && settled == Some(expected)
            && (if lease_renews_rule(expected, current, true) { compared == Some(current) } else { compared == Some(expected) });
        assert(exact); // checks compared_lease_rule with retained_revive_readback_client::a_snapshot_takes_only_a_renewal in retained_revive_readback::a_snapshot_accepts_only_a_renewal_of_its_lease
    }

/// The same inputs have one answer.
proof fn stored_target_matches_has_one_answer<T, F: FnOnce(T, T) -> bool>(
    stored: Option<T>, requested: T, same: F, one: bool, other: bool,
)
    requires
        stored matches Some(recorded) ==> (same.requires((recorded, requested))
        && retained_comparison_single_answer(same, (recorded, requested))),
        stored_target_rule(stored, requested, same, one),
        stored_target_rule(stored, requested, same, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn retained_row_matches_has_one_answer<T, F: FnOnce(T, T) -> bool>(
    counters: (StoredCounter, StoredCounter), expected: (u32, u64), stored: Option<T>, requested: T, same: F, one: bool, other: bool,
)
    requires
        stored matches Some(recorded) ==> (
        retained_row_counters_current(counters, expected)
        ==> (same.requires((recorded, requested))
            && retained_comparison_single_answer(same, (recorded, requested)))),
        retained_row_binding(counters, expected, stored, requested, same, one),
        retained_row_binding(counters, expected, stored, requested, same, other),
    ensures
        one == other,
{
}
}
