use crate::workspaces::rules::{cell_matches, StoredCell};
verus! {

pub open spec fn claim_revision_rule(observed: u64, claimed: u64, next: bool) -> bool {
    next <==> claimed as int == observed + 1
}

pub open spec fn claim_parent_rule(parent: ClaimParent<'_>, answer: ParentAnswer) -> bool {
    let held = parent.archive_pending || parent.captured || parent.status is Rotating;
    let same_owner = parent.owner@ == parent.agent_owner@;
    &&& (answer is NotFound <==> !same_owner)
    &&& (answer is Hold <==> same_owner && held)
}

pub open spec fn claim_child_rule(head: ClaimedHead, current: bool) -> bool {
    current <==> head.revision == head.observed_revision && head.sequence == head.claimed_sequence
}

pub open spec fn claim_inspection_rule(marker: InspectionMarker<'_>, held: bool) -> bool {
    held <==> {
        &&& marker.operation is Some && marker.parked_operation is Some
        &&& marker.operation->0@ == marker.parked_operation->0@
        &&& marker.fence is Some && marker.fence == marker.parked_fence
        &&& !marker.confirmed
    }
}

pub open spec fn claim_exhausted_rule(claim: ExhaustedClaim, waits: bool) -> bool {
    waits <==> {
        &&& claim.waits_for_parent
        &&& claim.only_parent_conflicts
        &&& claim.status is Starting
        &&& claim.operation == Some((MajorOpKind::StartAgent, OpExecPhase::Executing))
        &&& claim.untouched
    }
}

pub open spec fn claim_adoption_rule<T>(pending: bool, marker: Option<T>, condition: AdoptionCondition<T>) -> bool {
    &&& (condition is Free <==> !pending)
    &&& (pending && marker is Some ==> condition == AdoptionCondition::Same(marker->0))
    &&& (condition is Absent <==> pending && marker is None)
}

pub open spec fn claim_path_rule(term: ClaimTerm, path: &str) -> bool {
    path@ == match term {
        ClaimTerm::LastSequence => "last_seq"@,
        ClaimTerm::Title => "record.title"@,
        ClaimTerm::Absent(field) => field@,
    }
}

/// A stored row as an equality query sees it. `fields` has every path that exists.
pub struct StoredRow {
    pub cell: spec_fn(ClaimTerm) -> StoredCell,
    pub fields: Set<Seq<char>>,
}

pub open spec fn claim_term_holds(term: ClaimTerm, row: StoredRow, read: spec_fn(ClaimTerm) -> int) -> bool {
    match term {
        ClaimTerm::Absent(field) => !row.fields.contains(field@),
        _ => cell_matches((row.cell)(term), read(term)),
    }
}

/// What the query with these four terms answers for a stored Agent.
pub open spec fn claim_selected(terms: [ClaimTerm; 4], row: StoredRow, read: spec_fn(ClaimTerm) -> int) -> bool {
    &&& claim_term_holds(terms@[0], row, read)
    &&& claim_term_holds(terms@[1], row, read)
    &&& claim_term_holds(terms@[2], row, read)
    &&& claim_term_holds(terms@[3], row, read)
}

pub open spec fn claim_terms_rule(terms: [ClaimTerm; 4]) -> bool {
    forall |row: StoredRow, read: spec_fn(ClaimTerm) -> int|
        #[trigger] claim_selected(terms, row, read) <==> {
            &&& cell_matches((row.cell)(ClaimTerm::LastSequence), read(ClaimTerm::LastSequence))
            &&& cell_matches((row.cell)(ClaimTerm::Title), read(ClaimTerm::Title))
            &&& !row.fields.contains("channel_reuse_cleanup_execution"@)
            &&& !row.fields.contains("owned_workspace_cleanup_admission_v1"@)
        }
}

pub open spec fn claim_retry_hint_agent_rule<T>(enabled: bool, agent: T, result: Option<T>) -> bool {
    if enabled { result == Some(agent) } else { result is None }
}

pub open spec fn claim_retry_hint_evidence_rule<T, A, P>(observed: Option<T>, agent: A, parent: P, result: Option<(T, A, P)>) -> bool {
    match observed {
        Some(value) => result == Some((value, agent, parent)),
        None => result is None,
    }
}

}
