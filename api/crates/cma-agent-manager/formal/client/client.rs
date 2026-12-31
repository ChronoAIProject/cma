use cma_agent_manager::{
    bundle_start,
    config::{
        home_backup::{backup_refusal, valid_dns_label},
        launch::{launch_allowance, LaunchAllowance},
        usage_cursors::cursor_refusal,
    },
    dependency_failure, failure_within_restart_window, inventory_route_path, next_backoff,
    readiness_failure, restart_backoff, restart_delay, within_startup_grace, worker_is_available,
    decimal_value, parse_transaction_drain, reservation_plan,
    label_segment, valid_dns_subdomain, worker_stall_plan,
    entry_refusal, migration_publication_refusal, pair_separator, select_migration_entry, strict_switch,
    BundleStart, EntryRefusal,
};
use vstd::prelude::*;

verus! {

pub fn check_erasure_drain(raw: &[u8]) {
    let result = parse_transaction_drain(raw);
    let minimum_bytes: &[u8] = &[b'1', b'2', b'0'];
    let maximum_bytes: &[u8] = &[b'8', b'6', b'4', b'0', b'0'];
    let below_bytes: &[u8] = &[b'1', b'1', b'9'];
    let minimum = parse_transaction_drain(minimum_bytes);
    let maximum = parse_transaction_drain(maximum_bytes);
    let below = parse_transaction_drain(below_bytes);
    let padded = parse_transaction_drain(&[b'0', b'1', b'2', b'0']);
    assert(match result { Some(value) => 120 <= value <= 86400, None => true }); // checks drain_rule as drain_rule with check_erasure_drain in account_erasure_readers_preserve_defaults_and_refusals
    proof {
        reveal_with_fuel(decimal_value, 6);
        assert forall|i: int| 0 <= i < 3 implies 48 <= #[trigger] minimum_bytes@[i] <= 57 by {};
        assert forall|i: int| 0 <= i < 5 implies 48 <= #[trigger] maximum_bytes@[i] <= 57 by {};
        assert(decimal_value(minimum_bytes@, 3) == 120);
        assert(decimal_value(maximum_bytes@, 5) == 86400);
        assert(decimal_value(below_bytes@, 3) == 119);
    }
    assert(minimum == Some(120));
    assert(maximum == Some(86400));
    assert(below.is_none());
    assert(padded.is_none());
}

pub fn check_reservation(total: usize, reserved: usize, requested: usize) {
    let plan = reservation_plan(total, reserved, requested);
    let one_slot_left = reservation_plan(4, 1, 2);
    let would_take_last = reservation_plan(4, 3, 1);
    let zero = reservation_plan(4, 0, 0);
    let ghost correct = match plan {
        Some((count, next)) => count > 0 && count as int == requested as int
            && next as int - reserved as int == requested as int && total > next,
        None => requested == 0 || requested as int > 4_294_967_295
            || total as int - reserved as int <= requested as int,
    };
    assert(correct); // checks reservation_rule as reservation_rule with check_reservation in reservations_leave_one_shared_slot_until_a_lane_drops
    assert(one_slot_left == Some((2, 3)));
    assert(would_take_last.is_none());
    assert(zero.is_none());
}

pub fn check_inventory_route(method: &str, path: &str) {
    let route = inventory_route_path(method, path);
    let ghost expected = if path@ == "/api/v1/agents"@ {
        Some("/api/v1/agents"@)
    } else if path@ == "/api/v1/agents/provenance"@ {
        Some("/api/v1/agents/provenance"@)
    } else if path@ == "/api/v1/sandboxes"@ {
        Some("/api/v1/sandboxes"@)
    } else {
        None
    };
    let ghost expected = if method@ == "HEAD"@ || method@ == "GET"@ {
        expected
    } else {
        None
    };
    let ghost observed = match route {
        Some(label) => Some(label@),
        None => None,
    };
    assert(observed == expected); // checks inventory_route_rule as inventory_route_path with check_inventory_route in public_inventory_route_matches_exact_methods_paths_and_query_forms
}

pub fn inventory_route_literals() {
    let agents = inventory_route_path("GET", "/api/v1/agents");
    let provenance = inventory_route_path("HEAD", "/api/v1/agents/provenance");
    let sandbox = inventory_route_path("GET", "/api/v1/sandboxes");
    let trailing_slash = inventory_route_path("GET", "/api/v1/agents/");
    let post = inventory_route_path("POST", "/api/v1/agents");
    proof {
        reveal_strlit("GET");
        reveal_strlit("HEAD");
        reveal_strlit("POST");
        reveal_strlit("/api/v1/agents");
        reveal_strlit("/api/v1/agents/");
        reveal_strlit("/api/v1/agents/provenance");
        reveal_strlit("/api/v1/sandboxes");
    }

    assert(match agents { Some(label) => label@ == "/api/v1/agents"@, None => false });
    assert(match provenance { Some(label) => label@ == "/api/v1/agents/provenance"@, None => false });
    assert(match sandbox { Some(label) => label@ == "/api/v1/sandboxes"@, None => false });
    assert(trailing_slash.is_none());
    assert(post.is_none());
}

pub fn check_dependency(age_ns: Option<u128>, failure: Option<&'static str>) {
    let result = dependency_failure(age_ns, failure);
    let last_fresh = dependency_failure(Some(4_999_999_999), None);
    let first_stale = dependency_failure(Some(5_000_000_000), Some("deadline"));
    let pending = dependency_failure(None, None);
    assert(age_ns.is_some() && age_ns.unwrap() < 5_000_000_000 ==> result == failure); // checks dependency_rule as dependency_rule with check_dependency in readiness_uses_the_current_dependency_verdict_ahead_of_worker_failure
    assert(last_fresh.is_none());
    assert(match first_stale { Some(reason) => reason@ == "stale"@, None => false });
    assert(match pending { Some(reason) => reason@ == "pending"@, None => false });
}

pub fn check_readiness(dependency_failed: bool, workers_available: bool) {
    let result = readiness_failure(dependency_failed, workers_available);
    let both_failed = readiness_failure(true, false);
    let worker_failed = readiness_failure(false, false);
    let ready = readiness_failure(false, true);
    assert(result.is_none() == (!dependency_failed && workers_available)); // checks readiness_rule as readiness_rule with check_readiness in readiness_uses_the_current_dependency_verdict_ahead_of_worker_failure
    assert(match both_failed { Some(reason) => reason@ == "store"@, None => false });
    assert(match worker_failed { Some(reason) => reason@ == "workers"@, None => false });
    assert(ready.is_none());
}

pub fn check_worker_availability(required: bool, state: &str) {
    let result = worker_is_available(required, state);
    let optional = worker_is_available(false, "starting");
    let starting = worker_is_available(true, "starting");
    proof { reveal_strlit("starting"); reveal_strlit("running"); }
    assert(result == (!required || state@ == "running"@)); // checks worker_availability_rule as worker_availability_rule with check_worker_availability in readiness_uses_the_current_dependency_verdict_ahead_of_worker_failure
    assert(optional && !starting);
}

pub fn check_startup_grace(age_ns: u128) {
    let result = within_startup_grace(age_ns);
    let before = within_startup_grace(4_999_999_999);
    let expired = within_startup_grace(5_000_000_000);
    assert(result == (age_ns <= 4_999_999_999)); // checks startup_grace_rule as startup_grace_rule with check_startup_grace in readiness_uses_the_current_dependency_verdict_ahead_of_worker_failure
    assert(before && !expired);
}

pub fn check_failure_window(age_ns: u128) {
    let retained = failure_within_restart_window(age_ns);
    let recent = failure_within_restart_window(59_999_999_999);
    let expired = failure_within_restart_window(60_000_000_000);
    assert(retained == (age_ns <= 59_999_999_999)); // checks failure_window_rule as failure_window_rule with check_failure_window in restart_backoff_is_limited_at_the_fifth_failure
    assert(recent && !expired);
}

pub fn check_worker_stall(status: &'static str, wake_expired: bool, discovery_expired: bool) {
    let (label, restart) = worker_stall_plan(status, wake_expired, discovery_expired);
    let late_scan = worker_stall_plan("running", false, true);
    let late_wake = worker_stall_plan("suspected_stall", true, false);
    let draining = worker_stall_plan("draining", true, true);
    proof {
        reveal_strlit("running");
        reveal_strlit("suspected_stall");
        reveal_strlit("draining");
    }
    assert(restart == (wake_expired && (status@ == "starting"@ || status@ == "running"@ || status@ == "suspected_stall"@))); // checks worker_stall_rule as worker_stall_rule with check_worker_stall in a_late_discovery_marks_unavailable_before_the_scheduling_deadline
    assert(match label { Some(value) => value@ == "suspected_stall"@, None => true });
    assert(match late_scan.0 { Some(value) => value@ == "suspected_stall"@, None => false });
    assert(!late_scan.1);
    assert(late_wake == (None, true));
    assert(draining == (None, false));
}

pub fn check_reset_backoff(previous_failures: usize, previous_delay: u64) {
    let delay = restart_backoff(previous_failures, previous_delay);
    let reset = restart_backoff(0, 16);
    let retained = restart_backoff(1, 16);
    assert(delay == if previous_failures == 0 { 1 } else { previous_delay }); // checks reset_backoff_rule as reset_backoff_rule with check_reset_backoff in restart_backoff_is_limited_at_the_fifth_failure
    assert(reset == 1 && retained == 16);
}

pub fn check_restart_delay(failures: usize, previous: u64) {
    let (label, delay) = restart_delay(failures, previous);
    let limited = restart_delay(5, 8);
    let before_limit = restart_delay(4, 8);
    assert(failures < 5 ==> label@ == "backoff"@ && delay == previous); // checks restart_delay_rule as restart_delay_rule with check_restart_delay in restart_backoff_is_limited_at_the_fifth_failure
    assert(limited.0@ == "restart_limited"@ && limited.1 == 60);
    assert(before_limit.0@ == "backoff"@ && before_limit.1 == 8);
}

pub fn check_next_backoff(previous: u64) {
    let delay = next_backoff(previous);
    let doubled = next_backoff(3);
    let capped = next_backoff(9);
    assert(delay <= 16 && (previous <= 8 ==> delay as int == 2 * previous as int)); // checks next_backoff_rule as next_backoff_rule with check_next_backoff in restart_backoff_is_limited_at_the_fifth_failure
    assert(doubled == 6);
    assert(capped == 16);
}

pub fn check_cursor_validation(signed: bool, snapshot: bool, strict: bool) {
    let refusal = cursor_refusal(signed, snapshot, strict);
    let both = cursor_refusal(false, true, true);
    let signed_modes = cursor_refusal(true, true, true);
    assert(refusal.is_some() == (!signed && (snapshot || strict))); // checks cursor_rule as cursor_rule with check_cursor_validation in startup_usage_cursor_requirements_report_the_first_refusal
    assert(match both { Some(reason) => reason@ == "CHRONO_USAGE_SNAPSHOT_CURSORS_ENABLED requires CHRONO_USAGE_SIGNED_CURSORS_ENABLED"@, None => false });
    assert(signed_modes.is_none());
}

pub fn check_backup_validation(class_valid: Option<bool>, enabled: bool, interval: u64, in_flight: u16) {
    let verdict = backup_refusal(class_valid, enabled, interval, in_flight);
    let accepted = backup_refusal(None, false, 1800, 2);
    let bad_class = backup_refusal(Some(false), true, 0, 0);
    let long_interval = backup_refusal(Some(true), false, 1801, 1);
    assert(verdict.is_none() == (class_valid != Some(false) && !enabled && 1 <= interval <= 1800 && in_flight > 0)); // checks backup_rule as backup_rule with check_backup_validation in startup_home_backup_preserves_defaults_and_refusal_order
    assert(accepted.is_none());
    assert(match bad_class { Some(reason) => reason@ == "CHRONO_HOME_BACKUP_SNAPSHOT_CLASS must be a DNS subdomain"@, None => false });
    assert(match long_interval { Some(reason) => reason@ == "CHRONO_HOME_BACKUP_INTERVAL_SECONDS must be in 1..=1800"@, None => false });
}

pub fn check_dns_label(label: &[u8]) {
    let accepted = valid_dns_label(label);
    let literal = valid_dns_label(&[b'a', b'-', b'2']);
    let leading_hyphen = valid_dns_label(&[b'-', b'a']);
    let uppercase = valid_dns_label(&[b'A']);
    let ghost within_limit = 1 <= label.len() <= 63;
    let ghost permitted = forall|index: int| 0 <= index < label.len() ==> {
        let octet = #[trigger] label@[index];
        if octet == 45 {
            0 < index && index + 1 < label.len()
        } else {
            48 <= octet <= 57 || 97 <= octet <= 122
        }
    };
    assert(accepted == (within_limit && permitted)); // checks dns_label_rule as dns_label_rule with check_dns_label in startup_home_backup_preserves_defaults_and_refusal_order
    assert(literal);
    assert(!leading_hyphen);
    assert(!uppercase);
}

pub fn check_dns_subdomain(bytes: &[u8]) {
    let accepted = valid_dns_subdomain(bytes);
    let two_labels = valid_dns_subdomain(&[b'a', b'.', b'2']);
    let repeated_separator: &[u8] = &[b'a', b'.', b'.', b'2'];
    let final_separator: &[u8] = &[b'a', b'.'];
    let empty_label = valid_dns_subdomain(repeated_separator);
    let trailing_dot = valid_dns_subdomain(final_separator);
    assert(accepted ==> bytes.len() <= 253); // checks subdomain_rule as subdomain_rule with check_dns_subdomain in startup_home_backup_preserves_defaults_and_refusal_order
    assert(label_segment(repeated_separator@, 2, 2));
    assert(label_segment(final_separator@, 2, 2));
    assert(two_labels);
    assert(!empty_label);
    assert(!trailing_dot);
}

pub fn check_bundle_start(bytes: usize, bound: usize, empty: bool) {
    let result = bundle_start(bytes, bound, empty);
    let bounded_empty = bundle_start(16384, 16384, true);
    let oversized = bundle_start(16385, 16384, true);
    assert(matches!(result, BundleStart::Oversized) == (bytes > bound)); // checks bundle_start_rule as bundle_start_rule with check_bundle_start in feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
    assert(matches!(bounded_empty, BundleStart::Empty));
    assert(matches!(oversized, BundleStart::Oversized));
}

pub fn check_pair_separator(bytes: &[u8]) {
    let result = pair_separator(bytes);
    let two_equals = pair_separator(&[b'x', b'=', b'=']);
    let missing_pair = pair_separator(&[b'x', b',', b'y', b'=']);
    let ghost earliest = match result {
        Some(index) => index < bytes.len()
            && bytes@[index as int] == 61
            && (forall|earlier: int| 0 <= earlier < index
                ==> (#[trigger] bytes@[earlier]) != 44 && bytes@[earlier] != 61),
        None => bytes.len() > 1 && bytes@[1] == 61 && bytes@[0] != 44 && bytes@[0] != 61 ==> false,
    };
    assert(earliest); // checks pair_separator_rule as pair_separator_rule with check_pair_separator in feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
    assert(two_equals == Some(1));
    assert(missing_pair.is_none());
}

pub fn check_strict_switch(raw: Option<&str>, default: bool) {
    let selected = strict_switch(raw, default);
    let absent = strict_switch(None, true);
    let off = strict_switch(Some("false"), true);
    let uppercase = strict_switch(Some("TRUE"), false);
    proof { reveal_strlit("true"); reveal_strlit("false"); reveal_strlit("TRUE"); }
    let ghost expected = match raw {
        None => Some(default),
        Some(text) => if text@ == "true"@ { Some(true) }
            else if text@ == "false"@ { Some(false) } else { None },
    };
    assert(selected == expected); // checks strict_switch_rule as strict_switch_rule with check_strict_switch in launch_allowance_uses_the_operator_setting
    assert(absent == Some(true) && off == Some(false) && uppercase.is_none());
}

pub fn check_migration_publication(enabled: bool, has_policy: bool, has_bundle: bool) {
    let refusal = migration_publication_refusal(enabled, has_policy, has_bundle);
    let ready = migration_publication_refusal(true, true, true);
    let missing = migration_publication_refusal(true, false, true);
    let partial = migration_publication_refusal(false, true, false);
    assert(refusal.is_none() == ((has_policy && has_bundle) || (!enabled && !has_policy && !has_bundle))); // checks migration_publication_rule as migration_publication_rule with check_migration_publication in runtime_migration_requires_paired_publication_paths
    assert(ready.is_none());
    assert(match missing { Some(reason) => reason@ == "runtime migration activation requires policy and bundle publication paths"@, None => false });
    assert(match partial { Some(reason) => reason@ == "runtime migration policy and bundle paths must be configured together"@, None => false });
}

pub fn check_entry_refusal(string: bool, boolean: bool, valid: bool, duplicate: bool) {
    let result = entry_refusal(string, boolean, valid, duplicate);
    let unknown = entry_refusal(false, false, false, true);
    let repeated = entry_refusal(false, true, true, true);
    let empty_value = entry_refusal(false, true, false, true);
    assert(result.is_none() == ((string || boolean) && valid && !duplicate)); // checks entry_rule as entry_rule with check_entry_refusal in feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
    assert(matches!(unknown, Some(EntryRefusal::Unsupported)));
    assert(matches!(repeated, Some(EntryRefusal::Duplicate)));
    assert(matches!(empty_value, Some(EntryRefusal::Boolean)));
}

pub fn check_launch_allowance(allow: bool) {
    let selected = launch_allowance(allow);
    let off = launch_allowance(false);
    let on = launch_allowance(true);
    assert(matches!(selected, LaunchAllowance::Visitor) == allow); // checks launch_allowance_rule as launch_allowance_rule with check_launch_allowance in launch_allowance_uses_the_operator_setting
    assert(matches!(off, LaunchAllowance::Baseline));
    assert(matches!(on, LaunchAllowance::Visitor));
}

pub fn check_migration_match(entries: &[(&str, Option<&str>)], requested: &str) {
    let selected = select_migration_entry(entries, requested);
    let ghost exact_first_match = match selected {
        Some((found, observed)) => found < entries.len()
            && entries@[found as int].0@ == requested@
            && observed == entries@[found as int].1
            && (forall|earlier: int| 0 <= earlier < found ==> (#[trigger] entries@[earlier]).0@ != requested@),
        None => forall|earlier: int| 0 <= earlier < entries.len() ==> (#[trigger] entries@[earlier]).0@ != requested@,
    };
    assert(exact_first_match); // checks migration_entry_rule as migration_entry_rule with check_migration_match in migration_entry_selection_preserves_the_first_exact_match
}

pub fn migration_match_literals() {
    let fixture: &[(&str, Option<&str>)] = &[
        ("sbx_other", Some("wrong-observation")),
        ("sbx_requested", Some("selected-observation")),
        ("sbx_requested", None),
    ];
    let selected = select_migration_entry(fixture, "sbx_requested");
    let absent = select_migration_entry(fixture, "sbx_absent");
    proof {
        reveal_strlit("sbx_other");
        reveal_strlit("sbx_requested");
        reveal_strlit("sbx_absent");
    }
    assert(selected == Some((1, Some("selected-observation"))));
    assert(absent.is_none());
}

}

mod background_client;
mod background_accounting_client;
mod background_work_client;
mod oauth_client;
mod oauth_application_client;
mod feature_values_client;
mod startup_client;

mod access_client;
mod scalar_client;
mod proxy_network_client;
mod scalar_width_client;
mod observation_client;
mod worker_state_client;
mod cohort_update_client;
mod proc_fold_client;
mod build_stamp_client;
mod process_admission_client;
mod process_config_client;
mod startup_timing_client;
mod billing_config_client;
mod gateway_config_client;
mod provider_relay_client;
mod process_selector_client;
mod domain_config_client;

mod config_access_plan_client;
mod config_token_order_client;
mod config_list_client;
mod release_text_client;
mod migration_application_client;
mod feature_bundle_client;
