use cma::store::account_erasure::home_inventory_rules::*;
use vstd::prelude::*;

verus! {

fn zero_list_needs_explicit_native_enablement() {
    let enabled = native_inventory_enabled(Some(true));
    let disabled = native_inventory_enabled(Some(false));
    let missing = native_inventory_enabled(None);
    assert(enabled && !disabled && !missing); // checks native_inventory_enabled_rule with zero_list_needs_explicit_native_enablement in store::account_erasure::executor::homes::tests::physical_inventory_uses_the_configured_mode
}

fn nonempty_native_scope_always_needs_its_census() {
    let empty = native_census_required(0);
    let one = native_census_required(1);
    let many = native_census_required(usize::MAX);
    assert(!empty && one && many); // checks native_census_required_rule with nonempty_native_scope_always_needs_its_census in store::account_erasure::executor::homes::tests::physical_inventory_uses_the_configured_mode
}

fn even_one_resource_stops_the_next_read() {
    let empty = inventory_clear(0);
    let present = inventory_clear(1);
    assert(empty && !present); // checks inventory_clear_rule with even_one_resource_stops_the_next_read in store::account_erasure::executor::homes::tests::physical_inventory_reads_runtimes_before_homes
}

fn listed_home_may_match_either_identity() {
    let sandbox = listed_home_applies(true, false);
    let volume = listed_home_applies(false, true);
    let both = listed_home_applies(true, true);
    let neither = listed_home_applies(false, false);
    assert(sandbox && volume && both && !neither); // checks listed_home_applies_rule with listed_home_may_match_either_identity in store::account_erasure::executor::homes::tests::physical_inventory_retains_every_applicable_home
}

fn listed_home_selection_keeps_the_last_applicable_row() {
    let rows: &[ListedHome<'_>] = &[
        ListedHome { volume: "foreign", scoped_sandbox: false, known_volume: false },
        ListedHome { volume: "by-sandbox", scoped_sandbox: true, known_volume: false },
        ListedHome { volume: "other", scoped_sandbox: false, known_volume: false },
        ListedHome { volume: "by-volume", scoped_sandbox: false, known_volume: true },
    ];
    let matches = listed_home_matches(rows);
    proof! {
        reveal_with_fuel(listed_home_prefix, 5);
        assert(listed_home_prefix(rows@, rows@.len()) =~= seq!["by-sandbox", "by-volume"]);
    }
    assert(matches@ =~= seq!["by-sandbox", "by-volume"]); // checks listed_home_matches_rule with listed_home_selection_keeps_the_last_applicable_row in store::account_erasure::executor::homes::tests::physical_inventory_retains_every_applicable_home
}

fn exact_absence_uses_the_retained_home_policy() {
    let native_in_native = allocation_probe(true, true);
    let native_in_legacy = allocation_probe(false, true);
    let legacy_in_native = allocation_probe(true, false);
    let legacy_in_legacy = allocation_probe(false, false);
    assert(native_in_native is ConfirmExact && native_in_legacy is ConfirmExact && legacy_in_native is Unproven && legacy_in_legacy is Skip); // checks allocation_probe_rule with exact_absence_uses_the_retained_home_policy in store::account_erasure::executor::homes::tests::physical_inventory_uses_the_configured_mode
}

}
