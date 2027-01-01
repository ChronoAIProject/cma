use cma_core_store::workspace_removal_cascade::rules::*;
use cma_core_store::workspaces::rules::StoredCell;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use vstd::prelude::*;

verus! {
    pub fn a_foreign_or_sleeping_parent_advances_nothing(sandbox: &str, owner: &str, other: &str)
        requires other@ != sandbox@, other@ != owner@,
    {
        let own = CascadeParent {
            kind: MajorOpKind::RemoveWorkspace, status: SandboxStatus::Active,
            sandbox, claimed_sandbox: sandbox, owner, claimed_owner: owner,
        };
        let advances = removal_may_cascade(own);
        let creates = removal_may_cascade(CascadeParent { kind: MajorOpKind::CreateWorkspace, ..own });
        let paused = removal_may_cascade(CascadeParent { status: SandboxStatus::Paused, ..own });
        let moved = removal_may_cascade(CascadeParent { claimed_sandbox: other, ..own });
        let foreign = removal_may_cascade(CascadeParent { claimed_owner: other, ..own });
        assert(advances && !creates && !paused && !moved && !foreign); // checks cascade_parent_rule as removal-cascade-parent with workspace_removal_cascade_client::a_foreign_or_sleeping_parent_advances_nothing in workspace_removal_cascade::only_a_removal_under_its_own_active_sandbox_advances
    }

    pub fn a_rollback_needs_its_pinned_effect() {
        let executing = phase_proof(OpExecPhase::Executing);
        let rollback = phase_proof(OpExecPhase::FencingRollback);
        assert(executing.stored@ == "executing"@ && executing.guard is DeadlineIsAhead && rollback.stored@ == "fencing_rollback"@ && rollback.guard is TargetIsPinned); // checks cascade_phase_rule as removal-cascade-phase with workspace_removal_cascade_client::a_rollback_needs_its_pinned_effect in workspace_removal_cascade::the_workspace_is_selected_by_its_claimed_removal
    }

    pub fn only_a_rollback_waits_for_its_effect() {
        let executing = rollback_is_fencing(OpExecPhase::Executing);
        let rollback = rollback_is_fencing(OpExecPhase::FencingRollback);
        assert(!executing && rollback); // checks cascade_rollback_rule as removal-cascade-rollback with workspace_removal_cascade_client::only_a_rollback_waits_for_its_effect in workspace_removal_cascade::every_child_gets_its_next_control
    }

    pub fn another_operation_of_the_workspace_is_not_advanced(claimed: Ghost<spec_fn(CustodyTerm) -> int>, other: Ghost<int>)
        requires
            other@ != claimed@(CustodyTerm::Revision), other@ != claimed@(CustodyTerm::Operation), other@ != claimed@(CustodyTerm::Fence),
            other@ != claimed@(CustodyTerm::Member), other@ != claimed@(CustodyTerm::Phase), other@ != claimed@(CustodyTerm::Deadline),
    {
        let terms = cascade_custody_terms();
        let ghost differs = |field: CustodyTerm| |term: CustodyTerm| if term == field { StoredCell::One(other@) } else { StoredCell::One(claimed@(term)) };
        let ghost exact = StoredCustody {
            cell: |term: CustodyTerm| StoredCell::One(claimed@(term)),
            status: Set::empty().insert("removing"@), kind: Set::empty().insert("remove_workspace"@),
        };
        let ghost row = |field: CustodyTerm| StoredCustody { cell: differs(field), ..exact };
        let ghost settled = StoredCustody { status: Set::empty(), ..exact };
        let ghost creates = StoredCustody { kind: Set::empty(), ..exact };
        assert(custody_selected(terms, exact, claimed@) && !custody_selected(terms, settled, claimed@) && !custody_selected(terms, creates, claimed@) && !custody_selected(terms, row(CustodyTerm::Revision), claimed@) && !custody_selected(terms, row(CustodyTerm::Operation), claimed@) && !custody_selected(terms, row(CustodyTerm::Fence), claimed@) && !custody_selected(terms, row(CustodyTerm::Member), claimed@) && !custody_selected(terms, row(CustodyTerm::Phase), claimed@) && !custody_selected(terms, row(CustodyTerm::Deadline), claimed@)); // checks cascade_custody_rule as removal-cascade-custody with workspace_removal_cascade_client::another_operation_of_the_workspace_is_not_advanced in workspace_removal_cascade::the_workspace_is_selected_by_its_claimed_removal
    }

    pub fn a_changed_or_captured_sandbox_is_not_locked(read: Ghost<spec_fn(ParentTerm) -> int>, other: Ghost<int>)
        requires other@ != read@(ParentTerm::Id), other@ != read@(ParentTerm::Owner), other@ != read@(ParentTerm::Revision),
    {
        let terms = cascade_parent_terms();
        let ghost differs = |field: ParentTerm| |term: ParentTerm| if term == field { StoredCell::One(other@) } else { StoredCell::One(read@(term)) };
        let ghost exact = StoredParent {
            cell: |term: ParentTerm| StoredCell::One(read@(term)),
            status: Set::empty().insert("active"@), fields: Set::empty(),
            unset: Set::empty().insert("record.lifecycle.checkpoint_capture"@),
        };
        let ghost row = |field: ParentTerm| StoredParent { cell: differs(field), ..exact };
        let ghost paused = StoredParent { status: Set::empty(), ..exact };
        let ghost maintained = StoredParent { fields: Set::empty().insert("ledger_maintenance"@), ..exact };
        let ghost captured = StoredParent { unset: Set::empty(), ..exact };
        assert(parent_selected(terms, exact, read@) && !parent_selected(terms, paused, read@) && !parent_selected(terms, maintained, read@) && !parent_selected(terms, captured, read@) && !parent_selected(terms, row(ParentTerm::Id), read@) && !parent_selected(terms, row(ParentTerm::Owner), read@) && !parent_selected(terms, row(ParentTerm::Revision), read@)); // checks cascade_sandbox_rule as removal-cascade-sandbox with workspace_removal_cascade_client::a_changed_or_captured_sandbox_is_not_locked in workspace_removal_cascade::the_sandbox_is_locked_as_it_was_read
    }

    pub fn a_replaced_operation_keeps_no_custody(stored: u64, claimed: u64)
        requires stored != claimed,
    {
        let same = origin_is_unchanged(claimed, claimed);
        let replaced = origin_is_unchanged(stored, claimed);
        assert(same && !replaced); // checks cascade_origin_rule as removal-cascade-origin with workspace_removal_cascade_client::a_replaced_operation_keeps_no_custody in workspace_removal_cascade::a_replaced_operation_stops_before_the_sandbox_is_read
    }

    pub fn a_short_page_ends_the_children(limit: u16)
        requires limit > 0,
    {
        let full = another_page_follows(limit as usize, limit);
        let short = another_page_follows(limit as usize - 1, limit);
        assert(full && !short); // checks cascade_page_rule as removal-cascade-page with workspace_removal_cascade_client::a_short_page_ends_the_children in workspace_removal_cascade::every_page_of_children_is_read
    }

    pub fn a_begun_control_is_repeated() {
        let stopping = child_control(SandboxStatus::Active, AgentStatus::Stopping, None);
        let deleting = child_control(SandboxStatus::Active, AgentStatus::Deleting, None);
        let paused = child_control(SandboxStatus::Paused, AgentStatus::Stopping, Some(MajorOpKind::DeleteAgent));
        let ready = child_control(SandboxStatus::Active, AgentStatus::Ready, Some(MajorOpKind::StopAgent));
        let deleted = child_control(SandboxStatus::Active, AgentStatus::Deleted, None);
        let restart = child_control(SandboxStatus::Active, AgentStatus::Ready, Some(MajorOpKind::RemoveWorkspace));
        assert(stopping is Stop && deleting is Delete && paused is Delete && ready is Stop && deleted is Nothing && restart is Refuse); // checks cascade_child_rule as removal-cascade-child with workspace_removal_cascade_client::a_begun_control_is_repeated in workspace_removal_cascade::every_child_gets_its_next_control
    }

    pub fn a_refusal_ends_the_step() {
        let refused = attempt_is_repeated(AttemptFailure::Refused);
        let broken = attempt_is_repeated(AttemptFailure::Driver { transient: false });
        let aborted = attempt_is_repeated(AttemptFailure::Driver { transient: true });
        assert(!refused && !broken && aborted); // checks cascade_attempt_rule as removal-cascade-attempt with workspace_removal_cascade_client::a_refusal_ends_the_step in workspace_removal_cascade::only_a_known_abort_repeats_the_transaction
    }

    pub fn one_missing_parent_stops_the_children() {
        let both = parents_are_locked(1, 1);
        let sandbox = parents_are_locked(1, 0);
        let workspace = parents_are_locked(0, 1);
        assert(both && !sandbox && !workspace); // checks cascade_lock_rule as removal-cascade-lock with workspace_removal_cascade_client::one_missing_parent_stops_the_children in joined_evidence::both_parents_of_a_removal_are_locked
    }
}
