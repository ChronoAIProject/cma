use cma_core_store::agent_failure_pacing::retained_connection::rules::*;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus, WorktreeStatus};
use vstd::prelude::*;

verus! {

proof fn letters_differ()
    ensures
        "a"@ != "ab"@,
{
    reveal_strlit("a"); reveal_strlit("ab");
    assert("a"@.len() == 1 && "ab"@.len() == 2);
}

fn an_owner_retries_only_its_own_agent() {
    let own = retry_owner_accepted(Some("a"), "a");
    let other = retry_owner_accepted(Some("ab"), "a");
    let none = retry_owner_accepted(None, "a");
    proof { letters_differ(); }
    assert(own && !other && none); // checks retry_owner_rule with retained_retry_client::an_owner_retries_only_its_own_agent in retained_retry::only_the_same_candidate_is_current
}

fn any_changed_candidate_field_is_superseded() {
    let candidate = RetryCandidate {
        agent: "a", sandbox: "a", conversation: "a", runtime_generation: 1, revision: 2, recovery_eligible: true,
        active_work: false, guidance_revision: 3, context_eligible: true };
    let same = retry_candidate_current(false, Some(candidate), &candidate);
    let deleted = retry_candidate_current(true, Some(candidate), &candidate);
    let gone = retry_candidate_current(false, None, &candidate);
    let agent = retry_candidate_current(false, Some(RetryCandidate { agent: "ab", ..candidate }), &candidate);
    let sandbox = retry_candidate_current(false, Some(RetryCandidate { sandbox: "ab", ..candidate }), &candidate);
    let conversation = retry_candidate_current(false, Some(RetryCandidate { conversation: "ab", ..candidate }), &candidate);
    let generation = retry_candidate_current(false, Some(RetryCandidate { runtime_generation: 2, ..candidate }), &candidate);
    let revision = retry_candidate_current(false, Some(RetryCandidate { revision: 3, ..candidate }), &candidate);
    let ineligible = RetryCandidate { recovery_eligible: false, ..candidate };
    let refused = retry_candidate_current(false, Some(ineligible), &ineligible);
    let active = retry_candidate_current(false, Some(RetryCandidate { active_work: true, ..candidate }), &candidate);
    let guidance = retry_candidate_current(false, Some(RetryCandidate { guidance_revision: 4, ..candidate }), &candidate);
    let context = retry_candidate_current(false, Some(RetryCandidate { context_eligible: false, ..candidate }), &candidate);
    proof { letters_differ(); }
    assert(same && !deleted && !gone && !agent && !sandbox && !conversation && !generation && !revision && !refused && !active && !guidance && !context); // checks retry_candidate_rule with retained_retry_client::any_changed_candidate_field_is_superseded in retained_retry::only_the_same_candidate_is_current
}

fn every_parent_names_the_same_chain() {
    let lineage = RetryLineage {
        agent: "a", owner: "a", sandbox: "a", sandbox_owner: "a", workspace: "a", workspace_owner: "a", workspace_sandbox: "a",
        worktree_owner: "a", worktree_sandbox: "a", worktree_workspace: "a", worktree_agent: Some("a") };
    let intact = retry_lineage_intact(&lineage);
    let sandbox_owner = retry_lineage_intact(&RetryLineage { sandbox_owner: "ab", ..lineage });
    let workspace_owner = retry_lineage_intact(&RetryLineage { workspace_owner: "ab", ..lineage });
    let workspace_sandbox = retry_lineage_intact(&RetryLineage { workspace_sandbox: "ab", ..lineage });
    let worktree_owner = retry_lineage_intact(&RetryLineage { worktree_owner: "ab", ..lineage });
    let worktree_sandbox = retry_lineage_intact(&RetryLineage { worktree_sandbox: "ab", ..lineage });
    let worktree_workspace = retry_lineage_intact(&RetryLineage { worktree_workspace: "ab", ..lineage });
    let worktree_agent = retry_lineage_intact(&RetryLineage { worktree_agent: Some("ab"), ..lineage });
    let unbound = retry_lineage_intact(&RetryLineage { worktree_agent: None, ..lineage });
    proof { letters_differ(); }
    assert(intact && !sandbox_owner && !workspace_owner && !workspace_sandbox && !worktree_owner && !worktree_sandbox && !worktree_workspace && !worktree_agent && !unbound); // checks retry_lineage_rule with retained_retry_client::every_parent_names_the_same_chain in retained_retry::every_parent_names_the_same_chain
}

fn all_three_parents_are_ready() {
    let ready = retry_parents_ready(SandboxStatus::Active, WorkspaceStatus::Ready, WorktreeStatus::Ready);
    let sandbox = retry_parents_ready(SandboxStatus::Paused, WorkspaceStatus::Ready, WorktreeStatus::Ready);
    let workspace = retry_parents_ready(SandboxStatus::Active, WorkspaceStatus::Preparing, WorktreeStatus::Ready);
    let worktree = retry_parents_ready(SandboxStatus::Active, WorkspaceStatus::Ready, WorktreeStatus::Creating);
    assert(ready && !sandbox && !workspace && !worktree); // checks retry_parents_rule with retained_retry_client::all_three_parents_are_ready in retained_retry::every_parent_names_the_same_chain
}

fn one_changed_revision_is_another_observation() {
    let observed = RetryRevisions { agent: 1, command_generation: 2, sandbox: 3, workspace: 4, worktree: 5 };
    let same = same_observation(&observed, &observed);
    let agent = same_observation(&RetryRevisions { agent: 9, ..observed }, &observed);
    let command = same_observation(&RetryRevisions { command_generation: 9, ..observed }, &observed);
    let sandbox = same_observation(&RetryRevisions { sandbox: 9, ..observed }, &observed);
    let workspace = same_observation(&RetryRevisions { workspace: 9, ..observed }, &observed);
    let worktree = same_observation(&RetryRevisions { worktree: 9, ..observed }, &observed);
    assert(same && !agent && !command && !sandbox && !workspace && !worktree); // checks retry_revisions_rule with retained_retry_client::one_changed_revision_is_another_observation in retained_retry::a_marker_holds_its_own_observation
}

fn a_marker_holds_at_most_five_minutes() {
    let observed = RetryRevisions { agent: 1, command_generation: 2, sandbox: 3, workspace: 4, worktree: 5 };
    let stored = StoredRetry { class: "a", revisions: observed, attempts: 1, repeats: 0, until: Some(400) };
    let first = retry_held_until(Some(stored), &observed, 100);
    let last = retry_held_until(Some(stored), &observed, 399);
    let over = retry_held_until(Some(stored), &observed, 400);
    let far = retry_held_until(Some(stored), &observed, 99);
    let none = retry_held_until(None, &observed, 100);
    let unread = retry_held_until(Some(StoredRetry { until: None, ..stored }), &observed, 100);
    let moved = retry_held_until(Some(stored), &RetryRevisions { worktree: 6, ..observed }, 100);
    assert(first == Some(400u64) && last == Some(400u64) && over is None && far is None && none is None && unread is None && moved is None); // checks retry_held_rule with retained_retry_client::a_marker_holds_at_most_five_minutes in retained_retry::a_marker_holds_its_own_observation
}

fn only_the_same_refusal_counts_on() {
    let observed = RetryRevisions { agent: 1, command_generation: 2, sandbox: 3, workspace: 4, worktree: 5 };
    let stored = StoredRetry { class: "a", revisions: observed, attempts: 7, repeats: 2, until: None };
    let next = retry_step(Some(stored), "a", &observed, 20);
    let full = retry_step(Some(StoredRetry { attempts: u32::MAX, repeats: 9, ..stored }), "a", &observed, 0);
    let class = retry_step(Some(stored), "ab", &observed, 301);
    let moved = retry_step(Some(stored), "a", &RetryRevisions { agent: 9, ..observed }, 300);
    let none = retry_step(None, "a", &observed, 1);
    proof { letters_differ(); }
    assert(next.attempts == 8 && next.repeats == 3 && next.base == 20 && full.attempts == u32::MAX && full.repeats == 4 && full.base == 1 && class.attempts == 1 && class.repeats == 0 && class.base == 300 && moved.attempts == 1 && moved.repeats == 0 && none.attempts == 1 && none.repeats == 0 && none.base == 1); // checks retry_step_rule with retained_retry_client::only_the_same_refusal_counts_on in retained_retry::only_the_same_refusal_counts_on
}

fn an_admitted_operation_keeps_its_own_custody() {
    let applies = retained_inspection_applies(true, false);
    let disabled = retained_inspection_applies(false, false);
    let numbered = retained_inspection_applies(true, true);
    assert(applies && !disabled && !numbered); // checks retained_inspection_rule with retained_retry_client::an_admitted_operation_keeps_its_own_custody in retained_retry::a_park_needs_its_connection_and_runtime
}

fn a_park_without_its_custody_is_corrupt() {
    let captured = retained_observation(true, true, true);
    let fresh = retained_observation(true, true, false);
    let unsettled = retained_observation(false, true, true);
    let unbound = retained_observation(true, false, true);
    let absent = retained_observation(false, true, false);
    assert(captured is Captured && fresh is Captured && unsettled is Corrupt && unbound is Corrupt && absent is Absent); // checks retained_observation_rule with retained_retry_client::a_park_without_its_custody_is_corrupt in retained_retry::a_park_needs_its_connection_and_runtime
}

// One stored document, reduced to a retry and one other field.
struct Stored { boot: u64, retry: bool }

fn same_stored_value(left: &Stored, right: &Stored) -> (same: bool)
    ensures same == (*left == *right),
{
    left.boot == right.boot && left.retry == right.retry
}

fn a_requeued_review_is_confirmed_once_more() {
    let review = Stored { boot: 1, retry: false };
    let again = Stored { boot: 1, retry: true };
    let changed = Stored { boot: 2, retry: false };
    let park = RequeuedReview { retry: true, review: &review, accepted: &review, requeued: &again, tried: &review };
    let requeued = requeued_review_continues(&park, same_stored_value);
    let waiting = requeued_review_continues(&RequeuedReview { retry: false, ..park }, same_stored_value);
    let other = requeued_review_continues(&RequeuedReview { review: &changed, ..park }, same_stored_value);
    let tried = requeued_review_continues(&RequeuedReview { tried: &again, ..park }, same_stored_value);
    assert(requeued && !waiting && !other && !tried); // checks requeued_review_rule with retained_retry_client::a_requeued_review_is_confirmed_once_more in retained_retry::a_refused_confirmation_reads_the_stored_park
}

fn another_or_a_confirmed_park_settles_the_review() {
    let first = Stored { boot: 1, retry: false };
    let moved = Stored { boot: 2, retry: false };
    let expected = RetainedReview { id: 1, connection: Some(&first), binding: &first, confirmed: false };
    let done = RetainedReview { confirmed: true, ..expected };
    let replaced = retained_review_settled(&RetainedReview { id: 2, connection: None, binding: &moved, confirmed: false }, &expected, same_stored_value);
    let confirmed = retained_review_settled(&done, &expected, same_stored_value);
    let waiting = retained_review_settled(&expected, &expected, same_stored_value);
    let connection = retained_review_settled(&RetainedReview { connection: Some(&moved), ..done }, &expected, same_stored_value);
    let removed = retained_review_settled(&RetainedReview { connection: None, ..done }, &expected, same_stored_value);
    let binding = retained_review_settled(&RetainedReview { binding: &moved, ..done }, &expected, same_stored_value);
    assert(replaced && confirmed && !waiting && !connection && !removed && !binding); // checks retained_settled_rule with retained_retry_client::another_or_a_confirmed_park_settles_the_review in retained_retry::a_refused_confirmation_reads_the_stored_park
}

fn only_the_admitting_owner_parks_a_refusal() {
    let owner = RetryOwner { agent: "a", instance: "a", epoch: 7, protocol: 1 };
    let same = refusal_owner_matches(&owner, &owner);
    let agent = refusal_owner_matches(&owner, &RetryOwner { agent: "ab", ..owner });
    let instance = refusal_owner_matches(&owner, &RetryOwner { instance: "ab", ..owner });
    let epoch = refusal_owner_matches(&owner, &RetryOwner { epoch: 8, ..owner });
    let protocol = refusal_owner_matches(&owner, &RetryOwner { protocol: 2, ..owner });
    proof { letters_differ(); }
    assert(same && !agent && !instance && !epoch && !protocol); // checks refusal_owner_rule with retained_retry_client::only_the_admitting_owner_parks_a_refusal in retained_retry::only_the_admitting_owner_parks_a_refusal
}

fn an_unnamed_result_stays_unknown() {
    let stored = unknown_retry_committed(true, true);
    let missing = unknown_retry_committed(true, false);
    let unnamed = unknown_retry_committed(false, true);
    assert(stored && !missing && !unnamed); // checks unknown_retry_rule with retained_retry_client::an_unnamed_result_stays_unknown in retained_retry::captured_fields_keep_their_value_or_absence
}

fn a_captured_absence_stays_absent() {
    let value = captured_field(true);
    let absent = captured_field(false);
    assert(value is SameValue && absent is StillAbsent); // checks captured_field_rule with retained_retry_client::a_captured_absence_stays_absent in retained_retry::captured_fields_keep_their_value_or_absence
}

fn a_parent_fence_can_still_advance() {
    let range = parent_fence_range();
    assert(range.stored_type@ == "long"@ && range.from == 0 && range.below == i64::MAX); // checks parent_fence_range_rule with retained_retry_client::a_parent_fence_can_still_advance in retained_retry::captured_fields_keep_their_value_or_absence
}

fn only_a_missing_park_settles_the_confirmation() {
    let missing = park_readback::<u64>(StoredPark::Missing);
    let stored = park_readback(StoredPark::Document(7u64));
    let other = park_readback::<u64>(StoredPark::Other);
    assert(missing is Settled && stored == ParkReadback::Compare(7u64) && other is Corrupt); // checks park_readback_rule with retained_retry_client::only_a_missing_park_settles_the_confirmation in retained_retry::only_a_missing_park_settles_the_confirmation
}

fn any_captured_marker_is_cleared(marker: &u64) {
    let captured = marker_cleared(Some(marker));
    let absent = marker_cleared::<u64>(None);
    assert(captured && !absent); // checks marker_clear_rule with retained_retry_client::any_captured_marker_is_cleared in retained_retry::any_captured_marker_is_cleared
}

fn each_refusal_has_its_stored_name() {
    let n0 = connection_refusal_name(ConnectionRetryRefusal::RuntimeUnavailable);
    let n1 = connection_refusal_name(ConnectionRetryRefusal::ParentNotReady);
    assert(n0@ == "agent_runtime_unavailable"@ && n1@ == "agent_parent_not_ready"@); // checks connection_refusal_name_rule with retained_retry_client::each_refusal_has_its_stored_name in retained_retry::refusal_names_match_their_stored_form
}

/// The same inputs have one answer.
proof fn requeued_review_continues_has_one_answer<'a, T, F: Copy + Fn(&'a T, &'a T) -> bool>(
    park: &RequeuedReview<'a, T>, equal: F, one: bool, other: bool,
)
    requires
        forall |left: &'a T, right: &'a T| equal.requires((left, right)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
        requeued_review_rule(park, equal, one),
        requeued_review_rule(park, equal, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn retained_review_settled_has_one_answer<'a, T, F: Copy + Fn(&'a T, &'a T) -> bool>(
    current: &RetainedReview<'a, T>, expected: &RetainedReview<'a, T>, equal: F, one: bool, other: bool,
)
    requires
        forall |left: &'a T, right: &'a T| equal.requires((left, right)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
        retained_settled_rule(current, expected, equal, one),
        retained_settled_rule(current, expected, equal, other),
    ensures
        one == other,
{
}

}
