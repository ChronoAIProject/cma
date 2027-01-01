use cma_sandbox_ops::reconciliation_maintenance_rules::*;
use cma_sandbox_ops::rules::Phase;
use cma_types::content_digest::order::{first_difference, lex_less, symbol};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub fn check_maintenance_candidate_phase_rule(remaining: usize) {
    let phase = maintenance_candidate_phase(remaining);
    let empty = maintenance_candidate_phase(0);
    let next = maintenance_candidate_phase(1);
    let ghost exact = if remaining == 0 { phase is Candidates } else { phase is Profiles };
    assert(exact && empty is Candidates && next is Profiles); // checks maintenance_candidate_phase_rule with reconciliation_maintenance::check_maintenance_candidate_phase_rule in reconciliation_maintenance::maintenance_candidate_phase_rule
}

pub fn check_maintenance_hold_allows_rule(held: bool, manual: bool, own_only: bool) {
    let result = maintenance_hold_allows(held, manual, own_only);
    let own = maintenance_hold_allows(true, false, true);
    let cross = maintenance_hold_allows(true, false, false);
    assert(result == (!held || manual || own_only) && own && !cross); // checks maintenance_hold_allows_rule with reconciliation_maintenance::check_maintenance_hold_allows_rule in reconciliation_maintenance::maintenance_hold_allows_rule
}

pub fn check_maintenance_try_inactivity_rule(consumed: bool) {
    let route = maintenance_try_inactivity(consumed);
    let pending = maintenance_try_inactivity(false);
    let consumed_case = maintenance_try_inactivity(true);
    assert(route == !consumed && pending && !consumed_case); // checks maintenance_try_inactivity_rule with reconciliation_maintenance::check_maintenance_try_inactivity_rule in reconciliation_maintenance::maintenance_try_inactivity_rule
}

pub fn check_maintenance_profile_route_rule(held: bool, manual: bool, own_only: bool) {
    let route = maintenance_profile_route(held, manual, own_only);
    let own = maintenance_profile_route(true, false, true);
    let shared = maintenance_profile_route(true, false, false);
    let ghost exact = if !held { route is Reconcile }
        else if manual || own_only { route is ManualUpdate } else { route is Skip };
    assert(exact && own is ManualUpdate && shared is Skip); // checks maintenance_profile_route_rule with reconciliation_maintenance::check_maintenance_profile_route_rule in reconciliation_maintenance::maintenance_profile_route_rule
}

pub fn check_maintenance_pause_rule(stop: bool, threshold: Option<u64>) {
    let result = maintenance_pause(stop, threshold);
    let spend = maintenance_pause(true, Some(30));
    let idle = maintenance_pause(false, Some(30));
    let disabled = maintenance_pause(false, None);
    let ghost exact = match threshold {
        _ if stop => result is SpendStop,
        Some(seconds) => result == MaintenancePause::Inactivity(seconds),
        None => result is Disabled,
    };
    assert(exact && spend is SpendStop && idle == MaintenancePause::Inactivity(30) && disabled is Disabled); // checks maintenance_pause_rule with reconciliation_maintenance::check_maintenance_pause_rule in reconciliation_maintenance::maintenance_pause_rule
}

pub fn check_maintenance_conflict_retry_rule(attempt: usize) {
    let actual = maintenance_conflict_retry(attempt);
    let second = maintenance_conflict_retry(2);
    let third = maintenance_conflict_retry(3);
    assert(actual == (attempt < 3) && second && !third); // checks maintenance_conflict_retry_rule with reconciliation_maintenance::check_maintenance_conflict_retry_rule in reconciliation_maintenance::maintenance_conflict_retry_rule
}

pub fn check_maintenance_inactivity_threshold_rule(enabled: bool, threshold: u64) {
    let result = maintenance_inactivity_threshold(enabled, threshold);
    let enabled_case = maintenance_inactivity_threshold(true, 31);
    let disabled_case = maintenance_inactivity_threshold(false, 31);
    let ghost exact = if enabled { result == Some(threshold) } else { result is None };
    assert(exact && enabled_case == Some(31u64) && disabled_case is None); // checks maintenance_inactivity_threshold_rule with reconciliation_maintenance::check_maintenance_inactivity_threshold_rule in reconciliation_maintenance::maintenance_inactivity_threshold_rule
}

pub fn check_maintenance_page_rule() {
    let first = ["one"];
    let fresh = maintenance_page(None, &first, 1, Some("one"));
    assert(fresh is Ok);
    let repeated = maintenance_page(Some("one"), &first, 0, None);
    proof {
        assert(first@.len() == 1);
        assert(first@[0] == "one");
        let bytes = "one".spec_bytes();
        assert(!lex_less(bytes, bytes)) by {
            if lex_less(bytes, bytes) {
                let index = choose|index: int| first_difference(bytes, bytes, index);
                assert(symbol(bytes, index) < symbol(bytes, index));
            }
        }
    }
    proof {
        use cma_sandbox_ops::reconciliation_maintenance_rules::maintenance_row_advances;
        assert(!maintenance_row_advances(Some("one"), first@, 0));
        assert(exists|index: int| 0 <= index < first@.len()
            && !#[trigger] maintenance_row_advances(Some("one"), first@, index));
    }
    assert(repeated == Err(MaintenancePageRefusal::Unordered)); // checks maintenance_page_rule with reconciliation_maintenance::check_maintenance_page_rule in reconciliation_maintenance::maintenance_page_rule
}

pub fn check_maintenance_read_disposition_rule(input: MaintenanceRead<u64>) {
    let ghost before = input;
    let observed = maintenance_read_disposition(input);
    let missing = maintenance_read_disposition::<u64>(MaintenanceRead::Missing);
    let quarantined = maintenance_read_disposition::<u64>(MaintenanceRead::Quarantined);
    let present = maintenance_read_disposition(MaintenanceRead::Present(17u64));
    let ghost expected = match before {
        MaintenanceRead::Missing => Err(false),
        MaintenanceRead::Quarantined => Err(true),
        MaintenanceRead::Present(sandbox) => Ok(sandbox),
    };
    assert(observed == expected && missing == Err(false) && quarantined == Err(true) && present == Ok(17u64)); // checks maintenance_read_disposition_rule with reconciliation_maintenance::check_maintenance_read_disposition_rule in reconciliation_maintenance::maintenance_read_disposition_rule
}

pub fn check_maintenance_update_phase_rule(spend_stop: bool) {
    let current = maintenance_update_phase(spend_stop);
    let stopped = maintenance_update_phase(true);
    let enabled = maintenance_update_phase(false);
    assert((current is IdlePause) == spend_stop && (current is ManualUpdate) == !spend_stop && stopped is IdlePause && enabled is ManualUpdate); // checks maintenance_update_phase_rule with reconciliation_maintenance::check_maintenance_update_phase_rule in reconciliation_maintenance::maintenance_update_phase_rule
}

}
