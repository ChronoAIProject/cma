use crate::workspaces::rules::{cell_matches, StoredCell};
verus! {

pub open spec fn cascade_parent_rule(parent: CascadeParent<'_>, allowed: bool) -> bool {
    allowed <==> {
        &&& parent.kind is RemoveWorkspace
        &&& parent.status is Active
        &&& parent.sandbox@ == parent.claimed_sandbox@
        &&& parent.owner@ == parent.claimed_owner@
    }
}

pub open spec fn cascade_phase_rule(phase: OpExecPhase, proof: PhaseProof) -> bool {
    match phase {
        OpExecPhase::Executing => proof.stored@ == "executing"@ && proof.guard is DeadlineIsAhead,
        OpExecPhase::FencingRollback => proof.stored@ == "fencing_rollback"@ && proof.guard is TargetIsPinned,
    }
}

pub open spec fn cascade_rollback_rule(phase: OpExecPhase, waits: bool) -> bool {
    waits <==> phase is FencingRollback
}

/// The stored Workspace as an equality query sees it. A text field stands for the texts that match it:
/// the text itself, every text of a list, and none for any other value.
pub struct StoredCustody {
    pub cell: spec_fn(CustodyTerm) -> StoredCell,
    pub status: Set<Seq<char>>,
    pub kind: Set<Seq<char>>,
}

pub open spec fn custody_term_holds(term: CustodyTerm, row: StoredCustody, claimed: spec_fn(CustodyTerm) -> int) -> bool {
    match term {
        CustodyTerm::Status(status) => row.status.contains(status@),
        CustodyTerm::Kind(kind) => row.kind.contains(kind@),
        _ => cell_matches((row.cell)(term), claimed(term)),
    }
}

/// What the query with these terms answers for a stored Workspace.
pub open spec fn custody_selected(
    terms: [CustodyTerm; 8], row: StoredCustody, claimed: spec_fn(CustodyTerm) -> int,
) -> bool {
    &&& custody_term_holds(terms@[0], row, claimed)
    &&& custody_term_holds(terms@[1], row, claimed)
    &&& custody_term_holds(terms@[2], row, claimed)
    &&& custody_term_holds(terms@[3], row, claimed)
    &&& custody_term_holds(terms@[4], row, claimed)
    &&& custody_term_holds(terms@[5], row, claimed)
    &&& custody_term_holds(terms@[6], row, claimed)
    &&& custody_term_holds(terms@[7], row, claimed)
}

/// Exactly the Removing Workspaces whose numbered removal agrees with the claimed one in every field.
pub open spec fn cascade_custody_rule(terms: [CustodyTerm; 8]) -> bool {
    forall |row: StoredCustody, claimed: spec_fn(CustodyTerm) -> int|
        #[trigger] custody_selected(terms, row, claimed) <==> {
            &&& row.status.contains("removing"@)
            &&& row.kind.contains("remove_workspace"@)
            &&& cell_matches((row.cell)(CustodyTerm::Revision), claimed(CustodyTerm::Revision))
            &&& cell_matches((row.cell)(CustodyTerm::Operation), claimed(CustodyTerm::Operation))
            &&& cell_matches((row.cell)(CustodyTerm::Fence), claimed(CustodyTerm::Fence))
            &&& cell_matches((row.cell)(CustodyTerm::Member), claimed(CustodyTerm::Member))
            &&& cell_matches((row.cell)(CustodyTerm::Phase), claimed(CustodyTerm::Phase))
            &&& cell_matches((row.cell)(CustodyTerm::Deadline), claimed(CustodyTerm::Deadline))
        }
}

/// The stored Sandbox as the query sees it. `fields` has every path that exists,
/// `unset` every path that is missing, null or a list with a null.
pub struct StoredParent {
    pub cell: spec_fn(ParentTerm) -> StoredCell,
    pub status: Set<Seq<char>>,
    pub fields: Set<Seq<char>>,
    pub unset: Set<Seq<char>>,
}

pub open spec fn parent_term_holds(term: ParentTerm, row: StoredParent, read: spec_fn(ParentTerm) -> int) -> bool {
    match term {
        ParentTerm::Status(status) => row.status.contains(status@),
        ParentTerm::Absent(field) => !row.fields.contains(field@),
        ParentTerm::Unset(field) => row.unset.contains(field@),
        _ => cell_matches((row.cell)(term), read(term)),
    }
}

/// What the query with these terms answers for a stored Sandbox.
pub open spec fn parent_selected(
    terms: [ParentTerm; 6], row: StoredParent, read: spec_fn(ParentTerm) -> int,
) -> bool {
    &&& parent_term_holds(terms@[0], row, read)
    &&& parent_term_holds(terms@[1], row, read)
    &&& parent_term_holds(terms@[2], row, read)
    &&& parent_term_holds(terms@[3], row, read)
    &&& parent_term_holds(terms@[4], row, read)
    &&& parent_term_holds(terms@[5], row, read)
}

/// Exactly the Active Sandbox that was read, while neither maintenance nor a capture holds it.
pub open spec fn cascade_sandbox_rule(terms: [ParentTerm; 6]) -> bool {
    forall |row: StoredParent, read: spec_fn(ParentTerm) -> int|
        #[trigger] parent_selected(terms, row, read) <==> {
            &&& row.status.contains("active"@)
            &&& cell_matches((row.cell)(ParentTerm::Id), read(ParentTerm::Id))
            &&& cell_matches((row.cell)(ParentTerm::Owner), read(ParentTerm::Owner))
            &&& cell_matches((row.cell)(ParentTerm::Revision), read(ParentTerm::Revision))
            &&& !row.fields.contains("ledger_maintenance"@)
            &&& row.unset.contains("record.lifecycle.checkpoint_capture"@)
        }
}

pub open spec fn cascade_origin_rule(stored: u64, claimed: u64, same: bool) -> bool {
    same <==> stored == claimed
}

pub open spec fn cascade_page_rule(read: usize, limit: u16, more: bool) -> bool {
    more <==> read == limit
}

pub open spec fn cascade_child_rule(
    parent: SandboxStatus, child: AgentStatus, selected: Option<MajorOpKind>, control: ChildControl,
) -> bool {
    let begun = parent is Active && (child is Stopping || child is Deleting);
    &&& (control is Stop <==> (parent is Active && child is Stopping) || (!begun && selected == Some(MajorOpKind::StopAgent)))
    &&& (control is Delete <==> (parent is Active && child is Deleting) || (!begun && selected == Some(MajorOpKind::DeleteAgent)))
    &&& (control is Nothing <==> !begun && selected is None)
}

pub open spec fn cascade_attempt_rule(failure: AttemptFailure, again: bool) -> bool {
    again <==> (failure matches AttemptFailure::Driver { transient } && transient)
}

pub open spec fn cascade_lock_rule(sandboxes: u64, workspaces: u64, locked: bool) -> bool {
    locked <==> sandboxes == 1 && workspaces == 1
}

}
