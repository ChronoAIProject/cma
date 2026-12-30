use cma_core_store::direct_command_snapshot::rules::*;
use vstd::prelude::*;

verus! {
    fn bounds(segmented: bool) {
        let segment = row_plan(true);
        assert(segment == RowPlan {rows: 23, batch: 24, tail: Some(22)}); // checks direct_row_plan_rule with direct_command_snapshot_client::bounds in direct_command_snapshot::segmented_snapshot_reads_one_raw_tail_and_one_overflow_witness
        let ordinary = row_plan(false);
        assert(ordinary == RowPlan {rows: 13, batch: 14, tail: None});
        let plan = row_plan(segmented);
        assert(plan.batch as int == plan.rows as int + 1);
        if let Some(tail) = plan.tail { assert(segmented && tail as int + 1 == plan.rows as int); }
    }

    fn standing(facts: SnapshotFacts) {
        let deleted = snapshot_admission(SnapshotFacts {account_deletion: true, outer_claim: true, existing_command: true,
            explicit_policy: true, active_share: true, agent: false, worktree: false, workspace: false, sandbox: false});
        assert(deleted == Admission::AccountDeletion); // checks direct_snapshot_admission_rule with direct_command_snapshot_client::standing in direct_command_snapshot::account_deletion_precedes_replay_and_missing_lineage
        let exact = snapshot_admission(SnapshotFacts {account_deletion: false, outer_claim: false, existing_command: false,
            explicit_policy: false, active_share: false, agent: true, worktree: true, workspace: true, sandbox: true});
        assert(exact == Admission::Eligible);
        let (deleted, agent, workspace, share) = (facts.account_deletion, facts.agent, facts.workspace, facts.active_share);
        if let Admission::Eligible = snapshot_admission(facts) { assert(!deleted && agent && workspace && !share); }
    }

    fn queue(empty: bool, count: Option<i64>) {
        let exact = waiting(false, Some(7));
        assert(exact == Some(7u64)); // checks direct_waiting_rule with direct_command_snapshot_client::queue in direct_command_snapshot::queue_count_refuses_malformed_nonempty_results
        let bad = waiting(false, Some(-1));
        assert(bad.is_none());
        let missing = waiting(true, None);
        assert(missing == Some(0u64));
        if let Some(value) = waiting(empty, count) {
            assert((empty ==> value == 0) && (!empty ==> count.is_some() && value as int == count.unwrap() as int));
        }
    }
}
