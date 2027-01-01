use cma::store::account_erasure::guards::preflight_rules::{append_pending_keys, preflight_progress, PreflightObservation::*, billing_reads, legacy_credentials, missing_legacy_key, sandbox_delete_filter, sandbox_preflight, SandboxDeleteFilter, SandboxPreflight};
use vstd::prelude::*;

verus! {
fn preflight_replays_unchecked_billing_in_scope_order() {
    let checked = billing_reads(true, false);
    let unlinked = billing_reads(false, true);
    let linked = billing_reads(false, false);
    assert(checked is Skip && unlinked is Usage && linked is LinkedThenUsage); // checks erasure_preflight_billing_rule with preflight_replays_unchecked_billing_in_scope_order in store::account_erasure::guards::preflight_tests::billing_reads_only_visit_linked_sandboxes_before_usage
}
fn a_retained_archive_holds_before_physical_residue() {
    let both = sandbox_preflight(true, true, true);
    let physical = sandbox_preflight(false, true, true);
    let waiting = sandbox_preflight(false, false, true);
    let ready = sandbox_preflight(false, false, false);
    let ghost wait = waiting matches SandboxPreflight::InspectLease { waiting: true };
    let ghost clear = ready matches SandboxPreflight::InspectLease { waiting: false };
    assert(both is ArchiveHold && physical is PhysicalHold && wait && clear); // checks erasure_sandbox_preflight_rule with a_retained_archive_holds_before_physical_residue in store::account_erasure::guards::preflight_tests::the_archive_hold_precedes_physical_residue_and_waiting
}

fn only_unsealed_custody_gets_the_legacy_probe() {
    let historical = legacy_credentials(false);
    let sealed = legacy_credentials(true);
    assert(historical is Read && sealed is Skip); // checks erasure_legacy_credentials_rule with only_unsealed_custody_gets_the_legacy_probe in store::account_erasure::guards::preflight_tests::only_a_legacy_sandbox_reads_unsealed_credentials
}

fn a_recorded_key_suppresses_only_its_exact_identity(retained: &[String])
    requires
        retained@.len() == 2,
        retained@[0]@ == "first"@,
        retained@[1]@ == "last"@,
{
    let first = missing_legacy_key("first", retained);
    let last = missing_legacy_key("last", retained);
    let other = missing_legacy_key("First", retained);
    assert(!first && !last && other); // checks erasure_missing_legacy_key_rule with a_recorded_key_suppresses_only_its_exact_identity in store::account_erasure::guards::preflight_tests::each_retained_legacy_key_suppresses_only_that_exact_candidate
}

fn the_claim_filter_carries_the_original_claim_only_for_ready_rows() {
    let held = sandbox_delete_filter(true, Some(6u64));
    let ready = sandbox_delete_filter(false, Some(6u64));
    let unclaimed = sandbox_delete_filter::<u64>(false, None);
    let ghost exact = ready matches SandboxDeleteFilter::RequireClaim(claim) && claim == 6;
    assert(held is Hold && exact && unclaimed is RequireUnclaimed); // checks erasure_sandbox_filter_rule with the_claim_filter_carries_the_original_claim_only_for_ready_rows in store::account_erasure::guards::preflight_tests::only_a_ready_sandbox_can_keep_its_exact_claim_filter
}


fn a_clear_row_cannot_discard_pending_keys_or_an_unsettled_owner() {
    let earlier_busy = preflight_progress(false, false, &[SandboxUnfinished(true), PendingKeys(0), OwnerSettled(true)]);
    let later_unsettled = preflight_progress(false, false, &[SandboxUnfinished(false), PendingKeys(0), OwnerSettled(false)]);
    let middle_key = preflight_progress(false, false, &[SandboxUnfinished(false), PendingKeys(1), OwnerSettled(true)]);
    let old_wait = preflight_progress(true, false, &[]);
    let previous_more = preflight_progress(false, true, &[OwnerSettled(true)]);
    let clear = preflight_progress(false, false, &[]);
    assert(earlier_busy.waiting && earlier_busy.has_more && later_unsettled.waiting && later_unsettled.has_more && middle_key.waiting && middle_key.has_more && old_wait.waiting && old_wait.has_more && previous_more.has_more && !previous_more.waiting && !clear.waiting && !clear.has_more); // checks erasure_preflight_progress_rule with a_clear_row_cannot_discard_pending_keys_or_an_unsettled_owner in store::account_erasure::guards::preflight_tests::existing_preflight_work_survives_a_later_clear_observation
}

fn preserve_every_prior_and_new_key(retained: &mut Vec<String>, discovered: &[String])
    requires old(retained)@.len() == 1, discovered@.len() == 1,
{
    let ghost first = retained@[0];
    let ghost second = discovered@[0];
    append_pending_keys(retained, discovered);
    assert(retained@.len() == 2 && retained@[0] == first && retained@[1] == second); // checks erasure_pending_keys_rule with preserve_every_prior_and_new_key in store::account_erasure::guards::preflight_tests::pending_key_append_preserves_prior_order
}

}
