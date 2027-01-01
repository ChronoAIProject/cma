use cma_core_store::retained_provider_readback::revive_readback_rules::{
    compared_lease, reopen_deletions, retained_custody, retained_read_guard, retained_target,
    revive_generation_pinned, revive_slot_ready, stored_target_matches, ReopenDeletions,
    RetainedCustody, RetainedReadGuard, RetainedTarget,
};
use cma_operation_runner::fenced_timeout::QuiescenceTarget;
use cma_sandbox_domain::lease::{lease_renews_rule, ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::{status::WorktreeStatus, OpExecPhase};
use cma_core_store::retained_provider_readback::revive_readback_rules::stored_target_rule;
use vstd::prelude::*;

verus! {
    pub fn only_the_named_operation_is_read(is_sandbox: bool, same_kind: bool) {
        let executing = retained_read_guard(is_sandbox, same_kind, OpExecPhase::Executing);
        let rollback = retained_read_guard(true, true, OpExecPhase::FencingRollback);
        let live = retained_read_guard(true, true, OpExecPhase::Executing);
        assert((is_sandbox && same_kind || executing is Refused) && rollback is PhaseOnly && live is BeforeDeadline); // checks retained_read_guard_rule with retained_revive_readback_client::only_the_named_operation_is_read in retained_revive_readback::another_operation_is_refused_before_any_read
    }

    pub fn a_changed_generation_is_not_reopened(admitted: u64)
        requires admitted < u64::MAX
    {
        let exact = revive_generation_pinned(admitted, admitted);
        let advanced = revive_generation_pinned(admitted + 1, admitted);
        assert(exact && !advanced); // checks revive_generation_pinned_rule with retained_revive_readback_client::a_changed_generation_is_not_reopened in retained_revive_readback::a_reopened_batch_keeps_its_generation_deletions_and_worktrees
    }

    pub fn a_dispatched_batch_keeps_its_deletions(batch: u64) {
        let dispatched = reopen_deletions(Some(batch));
        let first = reopen_deletions(None::<u64>);
        assert((dispatched matches ReopenDeletions::Dispatched(kept) && kept == batch) && first is Pending); // checks reopen_deletions_rule with retained_revive_readback_client::a_dispatched_batch_keeps_its_deletions in retained_revive_readback::a_reopened_batch_keeps_its_generation_deletions_and_worktrees
    }

    pub fn an_agent_needs_its_own_ready_worktree() {
        proof { reveal_strlit("agent-a"); reveal_strlit("agent-b"); }
        let own = revive_slot_ready(WorktreeStatus::Ready, Some("agent-a"), "agent-a");
        let other = revive_slot_ready(WorktreeStatus::Ready, Some("agent-b"), "agent-a");
        let unowned = revive_slot_ready(WorktreeStatus::Ready, None, "agent-a");
        let removing = revive_slot_ready(WorktreeStatus::Removing, Some("agent-a"), "agent-a");
        assert("agent-a"@[6] != "agent-b"@[6]);
        assert(own && !other && !unowned && !removing); // checks revive_slot_ready_rule with retained_revive_readback_client::an_agent_needs_its_own_ready_worktree in retained_revive_readback::a_reopened_batch_keeps_its_generation_deletions_and_worktrees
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

    proof fn stored_target_matches_has_one_answer<T, F: FnOnce(T, T) -> bool>(
        stored: Option<T>, requested: T, same: F,
        one: bool, other: bool,
    )
        requires
            stored matches Some(recorded) ==> cma_core_store::rules::answers_one_result_for(same, recorded, requested),
            stored_target_rule(stored, requested, same, one),
            stored_target_rule(stored, requested, same, other),
        ensures
            one == other,
    {
    }
}
