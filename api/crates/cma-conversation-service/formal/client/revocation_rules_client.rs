use cma_conversation_service::revocation_rules::*;
use vstd::prelude::*;

verus! {

pub fn discovery_has_an_inclusive_cap() {
    let empty = revocation_page(8, 0, false);
    let limit = revocation_page(8, 8, true);
    let oversized = revocation_page(8, 9, false);
    let stalled = revocation_page(8, 0, true);
    assert(empty && limit && !oversized && !stalled); // checks revocation_page_rule with discovery_has_an_inclusive_cap in revocation_rules::discovery_has_an_inclusive_cap
}

pub fn an_identical_cursor_or_finished_row_cannot_be_discovered() {
    let prior = &[1u8, 9];
    let current = &[2u8, 0];
    let advances = revocation_discovery_entry(RevocationPhase::Pending, Some(prior), current);
    let same = revocation_discovery_entry(RevocationPhase::Pending, Some(current), current);
    let effective = revocation_discovery_entry(RevocationPhase::Effective, None, current);
    let initial = revocation_discovery_entry(RevocationPhase::Pending, None, current);
    proof {
        assert(cma_types::content_digest::order::first_difference(prior@, current@, 0));
        assert forall |i: int| !(#[trigger] cma_types::content_digest::order::first_difference(current@, current@, i)) by {};
    }
    assert(advances && !same && !effective && initial); // checks revocation_discovery_entry_rule with an_identical_cursor_or_finished_row_cannot_be_discovered in revocation_rules::an_identical_cursor_or_finished_row_cannot_be_discovered
}

pub fn only_a_full_page_returns_its_last_key() {
    let full = revocation_discovery_cursor(2, 2, Some(403u64));
    let short = revocation_discovery_cursor(2, 1, Some(597u64));
    assert(full == Some(403u64) && short is None); // checks revocation_discovery_cursor_rule with only_a_full_page_returns_its_last_key in revocation_rules::only_a_full_page_returns_its_last_key
}

pub fn an_effective_record_cannot_substitute_the_operation() {
    let wrong = revocation_capture("operation", "different", RevocationPhase::Effective);
    let ready = revocation_capture("operation", "operation", RevocationPhase::Effective);
    let pending = revocation_capture("operation", "operation", RevocationPhase::Pending);
    proof { reveal_strlit("operation"); reveal_strlit("different"); }
    assert(wrong is WrongOperation && ready is AlreadyEffective && pending is ReadMembers); // checks revocation_capture_rule with an_effective_record_cannot_substitute_the_operation in revocation_rules::an_effective_record_cannot_substitute_the_operation
}

pub fn a_member_has_the_exact_ordinal_and_epoch() {
    let exact = revocation_member(6, 7, 7, 13, 13);
    let outside = revocation_member(7, 8, 7, 13, 13);
    let skip = revocation_member(6, 8, 9, 13, 13);
    let prior_epoch = revocation_member(6, 7, 7, 13, 12);
    assert(exact && !outside && !skip && !prior_epoch); // checks revocation_member_rule with a_member_has_the_exact_ordinal_and_epoch in revocation_rules::a_member_has_the_exact_ordinal_and_epoch
}

pub fn text_and_number_fields_both_bind_evidence() {
    let original = RetainedIdentity { text: ["scope"], numbers: [17u64] };
    let wrong_text = RetainedIdentity { text: ["other"], numbers: [17u64] };
    let wrong_number = RetainedIdentity { text: ["scope"], numbers: [23u64] };
    let exact = revocation_identity(&original, &original);
    let wrong_scope = revocation_identity(&original, &wrong_text);
    let wrong_generation = revocation_identity(&original, &wrong_number);
    proof {
        reveal_strlit("scope"); reveal_strlit("other");
        assert(original.text@[0]@ != wrong_text.text@[0]@);
        assert(original.numbers@[0] != wrong_number.numbers@[0]);
    }
    assert(exact && !wrong_scope && !wrong_generation); // checks revocation_identity_rule with text_and_number_fields_both_bind_evidence in revocation_rules::text_and_number_fields_both_bind_evidence
}

pub fn finalized_readback_requires_identity_and_effective_phase() {
    let original = RetainedIdentity { text: ["operation"], numbers: [17u64] };
    let wrong = RetainedIdentity { text: ["operation"], numbers: [23u64] };
    let effective = revocation_finalized(&original, &original, RevocationPhase::Effective);
    let different = revocation_finalized(&original, &wrong, RevocationPhase::Effective);
    let pending = revocation_finalized(&original, &original, RevocationPhase::Pending);
    assert(original.numbers@[0] != wrong.numbers@[0]);
    assert(effective && !different && !pending); // checks revocation_finalized_rule with finalized_readback_requires_identity_and_effective_phase in revocation_rules::finalized_readback_requires_identity_and_effective_phase
}

pub fn only_an_exact_retained_barrier_skips_a_write() {
    let original = RetainedIdentity { text: ["request"], numbers: [3u64, 5] };
    let different = RetainedIdentity { text: ["request"], numbers: [3u64, 6] };
    let found = retained_barrier(Some(&original), &original);
    let wrong = retained_barrier(Some(&original), &different);
    let absent = retained_barrier(None, &original);
    assert(original.numbers@[1] != different.numbers@[1]);
    assert(found && !wrong && !absent); // checks retained_barrier_rule with only_an_exact_retained_barrier_skips_a_write in revocation_rules::only_an_exact_retained_barrier_skips_a_write
}


pub fn completed_members_require_the_original_barrier() {
    let completed = member_evidence(true, Some(7u64));
    let missing = member_evidence::<u64>(true, None);
    let in_progress = member_evidence(false, Some(13u64));
    assert(completed == MemberEvidence::ValidateRetained(7u64) && missing is MissingBarrier && in_progress is QueryParticipant); // checks member_evidence_rule with completed_members_require_the_original_barrier in revocation_rules::completed_members_require_the_original_barrier
}

pub fn only_all_successful_observations_permit_finalization() {
    let empty = revocation_finish::<u64>(0, &[]);
    let all = revocation_finish::<u64>(2, &[Ok(()), Ok(())]);
    let early = revocation_finish(2, &[Err(17u64), Ok(())]);
    let late = revocation_finish(2, &[Ok(()), Err(19u64)]);
    let missing = revocation_finish::<u64>(2, &[Ok(())]);
    let extra = revocation_finish::<u64>(1, &[Ok(()), Ok(())]);
    assert(empty && all && !early && !late && !missing && !extra); // checks revocation_finish_rule with only_all_successful_observations_permit_finalization in revocation_rules::only_all_successful_observations_permit_finalization
}

}
