use cma_account::erasure::*;
use vstd::prelude::*;

verus! {

pub fn protected_ancestry_alone_blocks_erasure() {
    let organization = protects_record(true, false);
    let linked = protects_record(false, true);
    let unrelated = protects_record(false, false);
    assert(organization && linked && !unrelated); // checks protection_rule as protection with protected_ancestry_alone_blocks_erasure in protection_covers_organization_and_linked_records
}

pub fn either_billing_obligation_blocks_erasure() {
    let pending = unsettled_billing(true, 0);
    let retained = unsettled_billing(false, 1);
    let settled = unsettled_billing(false, 0);
    assert(pending && retained && !settled); // checks billing_rule as billing with either_billing_obligation_blocks_erasure in billing_requires_all_obligations_to_settle
}

pub fn a_missing_time_or_early_observation_cannot_end_grace() {
    let deadline = purge_deadline_elapsed(Some(20), Some(20));
    let early = purge_deadline_elapsed(Some(20), Some(19));
    let unidentified = purge_deadline_elapsed(Some(20), None);
    assert(deadline && !early && !unidentified); // checks grace_rule as grace with a_missing_time_or_early_observation_cannot_end_grace in purge_grace_has_an_inclusive_deadline
}

pub fn purge_requires_the_current_retired_revision_without_debt() {
    let ready = purge_snapshot_admitted(3, 3, true, true, true);
    let stale = purge_snapshot_admitted(4, 3, true, true, true);
    let active = purge_snapshot_admitted(3, 3, false, true, true);
    let owed = purge_snapshot_admitted(3, 3, true, false, true);
    let early = purge_snapshot_admitted(3, 3, true, true, false);
    assert(ready && !stale && !active && !owed && !early); // checks purge_snapshot_rule as purge-snapshot with purge_requires_the_current_retired_revision_without_debt in purge_requires_retired_revision_grace_and_settled_revocations
}

pub fn retirement_refuses_any_live_custody() {
    let ready = retirement_custody_ready(true, false, false, false);
    let active = retirement_custody_ready(false, false, false, false);
    let runtime = retirement_custody_ready(true, true, false, false);
    let home = retirement_custody_ready(true, false, true, false);
    let archived = retirement_custody_ready(true, false, false, true);
    assert(ready && !active && !runtime && !home && !archived); // checks retirement_custody_rule as retirement-custody with retirement_refuses_any_live_custody in qualification_refuses_live_or_archived_custody
}

pub fn parent_fence_distinguishes_missing_and_observed_fields(observed: u64) {
    let present = retirement_parent_field(Some(observed));
    let absent = retirement_parent_field(None::<u64>);
    assert(present == ParentFence::Equals(observed) && absent == ParentFence::Absent); // checks parent_fence_rule as parent-field with parent_fence_distinguishes_missing_and_observed_fields in parent_fences_keep_presence_and_exact_value
    let zero = retirement_parent_field(Some(0u64));
    assert(zero == ParentFence::Equals(0u64));
}

pub fn exactly_one_retirement_parent_must_match() {
    let absent = retirement_parent_fenced(0);
    let matched = retirement_parent_fenced(1);
    let ambiguous = retirement_parent_fenced(2);
    assert(!absent && matched && !ambiguous); // checks parent_match_rule as parent-match with exactly_one_retirement_parent_must_match in parent_fences_keep_presence_and_exact_value
}

pub fn the_parent_fence_carries_the_claim_and_credential_fields(claim: &str) {
    let plan = retirement_parent_fields(claim);
    assert(plan@[3] == claim && plan@[4] == "credential_issuance_fence"); // checks parent_fields_rule as parent-fields with the_parent_fence_carries_the_claim_and_credential_fields in parent_fences_keep_presence_and_exact_value
    let literal = retirement_parent_fields("fixture_claim");
    assert(literal@ == seq!["retirement_seal", "retirement_expected_debt_groups", "purge_after", "fixture_claim", "credential_issuance_fence"]);
}

pub fn receipt_redaction_replaces_the_author_and_erases_the_text() {
    let removed = redact_comment_receipt("owner".to_owned(), "text".to_owned(), true, "deleted-account");
    let retained = redact_comment_receipt("other".to_owned(), "unchanged".to_owned(), false, "deleted-account");
    assert(removed.0@ == "deleted-account"@ && removed.1@.len() == 0 && retained.0@ == "other"@ && retained.1@ == "unchanged"@); // checks comment_receipt_rule as comment-receipt with receipt_redaction_replaces_the_author_and_erases_the_text in redaction_leaves_other_authors_and_text_intact
}

pub fn an_observed_deadline_never_fires_before_its_timestamp(due: i64, now: i64) {
    let elapsed = purge_deadline_elapsed(Some(due), Some(now));
    assert(elapsed ==> due <= now);
}

pub fn a_retirement_snapshot_never_authorizes_a_different_revision(revision: u64, expected: u64, retired: bool, revocations_clear: bool, grace_elapsed: bool) {
    let admitted = purge_snapshot_admitted(revision, expected, retired, revocations_clear, grace_elapsed);
    assert(admitted ==> revision == expected && retired && revocations_clear && grace_elapsed);
}


pub fn work_cannot_run_while_leased() {
    let free = work_due(true, true, None);
    let leased = work_due(true, true, Some(false));
    let expired = work_due(true, true, Some(true));
    assert(free && !leased && expired); // checks work_due_rule as work-due with work_cannot_run_while_leased in deletion_lease_and_completion_boundaries
}

pub fn destructive_work_requires_the_exact_live_fence(requested: u64) {
    let current = live_erasure_fence(true, Some((requested, true)), requested);
    let expired = live_erasure_fence(true, Some((requested, false)), requested);
    let absent = live_erasure_fence(true, None, requested);
    let stale = live_erasure_fence(true, Some((3, true)), 4);
    assert(current && !expired && !absent && !stale); // checks live_fence_rule as live-fence with destructive_work_requires_the_exact_live_fence in deletion_lease_and_completion_boundaries
}

pub fn deletion_completion_requires_a_proven_empty_final_scan() {
    let ready = completion_permitted(true, Some(true), true);
    let missing = completion_permitted(true, None, true);
    let retained = completion_permitted(true, Some(false), true);
    let early = completion_permitted(false, Some(true), true);
    assert(ready && !missing && !retained && !early); // checks completion_rule as completion with deletion_completion_requires_a_proven_empty_final_scan in deletion_lease_and_completion_boundaries
}

}
