use cma_core_store::child_writer_claims::rules::*;
use cma_core_store::workspaces::rules::StoredCell;
use vstd::prelude::*;

verus! {
    pub fn a_claim_takes_the_next_revision(observed: u64)
        requires 0 < observed < u64::MAX - 1,
    {
        let next = claim_is_next(observed, observed + 1);
        let same = claim_is_next(observed, observed);
        let later = claim_is_next(observed, observed + 2);
        let last = claim_is_next(u64::MAX, 0);
        assert(next && !same && !later && !last); // checks claim_revision_rule as writer-claim-revision with child_writer_claims_client::a_claim_takes_the_next_revision in child_writer_claims::a_claim_writes_the_agent_that_it_observed
    }

    pub fn a_captured_parent_takes_no_writer() {
        let open = ClaimParent { same_owner: true, archive_pending: false, captured: false, rotating: false, restored: false };
        let admitted = parent_answer(open);
        let restored = parent_answer(ClaimParent { rotating: true, restored: true, ..open });
        let rotating = parent_answer(ClaimParent { rotating: true, ..open });
        let captured = parent_answer(ClaimParent { captured: true, ..open });
        let archived = parent_answer(ClaimParent { archive_pending: true, ..open });
        let foreign = parent_answer(ClaimParent { same_owner: false, captured: true, ..open });
        assert(admitted is Admit && restored is Admit && rotating is Hold && captured is Hold && archived is Hold && foreign is NotFound); // checks claim_parent_rule as writer-claim-parent with child_writer_claims_client::a_captured_parent_takes_no_writer in child_writer_claims::a_held_parent_or_child_takes_no_writer
    }

    pub fn a_moved_agent_is_not_claimed(revision: u64, sequence: u64)
        requires revision < u64::MAX, sequence < u64::MAX,
    {
        let read = ClaimedHead { revision, observed_revision: revision, sequence, claimed_sequence: sequence };
        let current = child_is_current(read);
        let changed = child_is_current(ClaimedHead { revision: revision + 1, ..read });
        let written = child_is_current(ClaimedHead { sequence: sequence + 1, ..read });
        assert(current && !changed && !written); // checks claim_child_rule as writer-claim-child with child_writer_claims_client::a_moved_agent_is_not_claimed in child_writer_claims::a_changed_record_is_a_conflict
    }

    pub fn a_marker_of_an_older_operation_holds_nothing(own: &str, other: &str, fence: i64)
        requires own@ != other@, fence < i64::MAX,
    {
        let marker = InspectionMarker { operation: Some(own), parked_operation: Some(own), fence: Some(fence), parked_fence: Some(fence), confirmed: false };
        let held = inspection_is_held(marker);
        let confirmed = inspection_is_held(InspectionMarker { confirmed: true, ..marker });
        let older = inspection_is_held(InspectionMarker { parked_operation: Some(other), ..marker });
        let refenced = inspection_is_held(InspectionMarker { fence: Some((fence + 1) as i64), ..marker });
        let unnamed = inspection_is_held(InspectionMarker { operation: None, parked_operation: None, ..marker });
        let unfenced = inspection_is_held(InspectionMarker { fence: None, parked_fence: None, ..marker });
        assert(held && !confirmed && !older && !refenced && !unnamed && !unfenced); // checks claim_inspection_rule as writer-claim-inspection with child_writer_claims_client::a_marker_of_an_older_operation_holds_nothing in child_writer_claims::a_parked_inspection_holds_its_own_operation
    }

    pub fn only_an_untouched_start_waits() {
        let start = ExhaustedClaim { waits_for_parent: true, only_parent_conflicts: true, starting: true, untouched: true, executes_start: true };
        let waits = start_waits_for_parent(start);
        let disabled = start_waits_for_parent(ExhaustedClaim { waits_for_parent: false, ..start });
        let mixed = start_waits_for_parent(ExhaustedClaim { only_parent_conflicts: false, ..start });
        let running = start_waits_for_parent(ExhaustedClaim { starting: false, ..start });
        let touched = start_waits_for_parent(ExhaustedClaim { untouched: false, ..start });
        let other = start_waits_for_parent(ExhaustedClaim { executes_start: false, ..start });
        assert(waits && !disabled && !mixed && !running && !touched && !other); // checks claim_exhausted_rule as writer-claim-exhausted with child_writer_claims_client::only_an_untouched_start_waits in child_writer_claims::an_exhausted_claim_names_its_reason
    }

    pub fn an_absent_agent_proves_nothing() {
        let proved = stored_agent_proves_claim(Some(true));
        let changed = stored_agent_proves_claim(Some(false));
        let absent = stored_agent_proves_claim(None);
        assert(proved && !changed && !absent); // checks claim_evidence_rule as writer-claim-evidence with child_writer_claims_client::an_absent_agent_proves_nothing in child_writer_claims::an_uncertain_claim_needs_the_stored_agent
    }

    pub fn a_marker_is_kept_as_it_was_read(marker: u64) {
        let free = adoption_condition(false, Some(marker));
        let same = adoption_condition(true, Some(marker));
        let absent = adoption_condition(true, None::<u64>);
        assert(free is Free && same == AdoptionCondition::Same(marker) && absent is Absent); // checks claim_adoption_rule as writer-claim-adoption with child_writer_claims_client::a_marker_is_kept_as_it_was_read in child_writer_claims::the_agent_is_selected_as_it_was_read
    }

    pub fn each_term_reads_its_own_field(field: &'static str) {
        let sequence = claim_term_path(ClaimTerm::LastSequence);
        let title = claim_term_path(ClaimTerm::Title);
        let absent = claim_term_path(ClaimTerm::Absent(field));
        assert(sequence@ == "last_seq"@ && title@ == "record.title"@ && absent@ == field@); // checks claim_path_rule as writer-claim-path with child_writer_claims_client::each_term_reads_its_own_field in child_writer_claims::the_agent_is_selected_as_it_was_read
    }

    /// The row that was read. It also has a field that no term forbids, so not every list of terms selects it.
    pub open spec fn exact(read: spec_fn(ClaimTerm) -> int, kept: Seq<char>) -> StoredRow {
        StoredRow { cell: |term: ClaimTerm| StoredCell::One(read(term)), fields: Set::empty().insert(kept) }
    }

    /// The same row with another value in one field.
    pub open spec fn changed(read: spec_fn(ClaimTerm) -> int, kept: Seq<char>, field: ClaimTerm, other: int) -> StoredRow {
        StoredRow {
            cell: |term: ClaimTerm| if term == field { StoredCell::One(other) } else { StoredCell::One(read(term)) },
            ..exact(read, kept)
        }
    }

    /// The same row with one more field.
    pub open spec fn marked(read: spec_fn(ClaimTerm) -> int, kept: Seq<char>, field: Seq<char>) -> StoredRow {
        StoredRow { fields: Set::empty().insert(kept).insert(field), ..exact(read, kept) }
    }

    pub fn a_cleaned_agent_is_not_claimed(read: Ghost<spec_fn(ClaimTerm) -> int>, other: Ghost<int>, kept: &str)
        requires kept@ != "channel_reuse_cleanup_execution"@, kept@ != "owned_workspace_cleanup_admission_v1"@,
            other@ != read@(ClaimTerm::LastSequence), other@ != read@(ClaimTerm::Title),
    {
        let terms = child_claim_terms();
        assert(claim_selected(terms, exact(read@, kept@), read@) && !claim_selected(terms, changed(read@, kept@, ClaimTerm::LastSequence, other@), read@) && !claim_selected(terms, changed(read@, kept@, ClaimTerm::Title, other@), read@) && !claim_selected(terms, marked(read@, kept@, "channel_reuse_cleanup_execution"@), read@) && !claim_selected(terms, marked(read@, kept@, "owned_workspace_cleanup_admission_v1"@), read@)); // checks claim_terms_rule as writer-claim-terms with child_writer_claims_client::a_cleaned_agent_is_not_claimed in child_writer_claims::the_agent_is_selected_as_it_was_read
    }
}
