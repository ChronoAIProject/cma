use cma::store::account_erasure::guards::preflight_rules::{billing_reads, legacy_credentials, missing_legacy_key, sandbox_delete_filter, sandbox_preflight, SandboxDeleteFilter, SandboxPreflight};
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

}
