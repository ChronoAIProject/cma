use cma_sandbox_adapter::startup_breaker_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_restart_floor() {
    let case_0 = startup_restart_limit(2);
    let case_1 = startup_restart_limit(3);
    let case_2 = startup_restart_limit(u32::MAX);
    assert(!case_0 && case_1 && case_2); // checks startup_restart_limit_rule with startup_breaker_client::check_restart_floor in startup_breaker_policy::native_startup_restart_floor
}

pub fn check_recovery_history_window() {
    let case_0 = startup_recovery_history(2, 85_000_000_000);
    let case_1 = startup_recovery_history(3, 0);
    let case_2 = startup_recovery_history(3, 1);
    let case_3 = startup_recovery_history(3, 119_999_999_999);
    let case_4 = startup_recovery_history(3, 120_000_000_000);
    assert(!case_0 && !case_1 && case_2 && case_3 && !case_4); // checks startup_recovery_history_rule with startup_breaker_client::check_recovery_history_window in startup_breaker_policy::native_startup_recovery_history_window
}

pub fn check_record_capacity() {
    let case_0 = startup_record_eviction(1023, false);
    let case_1 = startup_record_eviction(1024, false);
    let case_2 = startup_record_eviction(1024, true);
    assert(!case_0 && case_1 && !case_2); // checks startup_record_eviction_rule with startup_breaker_client::check_record_capacity in startup_breaker_policy::native_startup_record_capacity
}

pub fn check_boot_replacement() {
    proof { reveal_strlit("boot"); reveal_strlit("other"); }
    let case_0 = startup_boot_replaced(None, "boot");
    let case_1 = startup_boot_replaced(Some("boot"), "boot");
    let case_2 = startup_boot_replaced(Some("other"), "boot");
    assert(!case_0 && !case_1 && case_2); // checks startup_boot_replaced_rule with startup_breaker_client::check_boot_replacement in startup_breaker_policy::native_startup_boot_replacement
}

pub fn check_delivery_observation() {
    proof { reveal_strlit("boot"); reveal_strlit("other"); reveal_strlit("process"); }
    let case_0 = startup_evidence_needed("boot", "boot", false, ("process", 5), ("process", 5));
    let case_1 = startup_evidence_needed("boot", "boot", false, ("process", 5), ("process", 6));
    let case_2 = startup_evidence_needed("boot", "boot", false, ("process", 5), ("other", 5));
    let case_3 = startup_evidence_needed("boot", "other", false, ("process", 5), ("other", 6));
    let case_4 = startup_evidence_needed("boot", "boot", true, ("process", 5), ("other", 6));
    assert(!case_0 && case_1 && case_2 && !case_3 && !case_4); // checks startup_evidence_needed_rule with startup_breaker_client::check_delivery_observation in startup_breaker_policy::native_startup_delivery_observation
}

pub fn check_waiting_observation() {
    proof { reveal_strlit("boot"); reveal_strlit("other"); reveal_strlit("process"); }
    let case_0 = startup_waiting_matches("boot", "boot", false, "process", "process");
    let case_1 = startup_waiting_matches("other", "boot", false, "process", "process");
    let case_2 = startup_waiting_matches("boot", "boot", true, "process", "process");
    let case_3 = startup_waiting_matches("boot", "boot", false, "process", "other");
    assert(case_0 && !case_1 && !case_2 && !case_3); // checks startup_waiting_evidence_rule with startup_breaker_client::check_waiting_observation in startup_breaker_policy::native_startup_waiting_observation
}

pub fn check_pending_delivery() {
    let case_0 = startup_delivery_pending(None);
    let case_1 = startup_delivery_pending(Some(false));
    let case_2 = startup_delivery_pending(Some(true));
    assert(!case_0 && case_1 && !case_2); // checks startup_delivery_pending_rule with startup_breaker_client::check_pending_delivery in startup_breaker_policy::native_startup_pending_delivery
}

pub fn check_fast_failure_window() {
    proof { reveal_strlit("other"); reveal_strlit("process"); }
    let case_0 = startup_fast_failure("process", "process", true, 120_000_000_000);
    let case_1 = startup_fast_failure("process", "process", true, 120_000_000_001);
    let case_2 = startup_fast_failure("process", "process", true, -1);
    let case_3 = startup_fast_failure("process", "process", false, 1);
    let case_4 = startup_fast_failure("process", "other", true, 1);
    assert(case_0 && !case_1 && case_2 && !case_3 && !case_4); // checks startup_fast_failure_rule with startup_breaker_client::check_fast_failure_window in startup_breaker_policy::native_startup_fast_failure_window
}

pub fn check_failure_opening() {
    let case_0 = startup_count_failure(1, false, false);
    let case_1 = startup_count_failure(2, false, false);
    let case_2 = startup_count_failure(0, true, false);
    let case_3 = startup_count_failure(0, true, true);
    let case_4 = startup_count_failure(u32::MAX, false, true);
    assert(case_0 == (2, false) && case_1 == (3, true) && case_2 == (1, true) && case_3 == (1, false) && case_4 == (u32::MAX, false)); // checks startup_count_failure_rule with startup_breaker_client::check_failure_opening in startup_breaker_policy::native_startup_failure_opening
}

pub fn check_probe_deadline() {
    let case_0 = startup_probe_pending(None);
    let case_1 = startup_probe_pending(Some(0));
    let case_2 = startup_probe_pending(Some(1));
    assert(!case_0 && !case_1 && case_2); // checks startup_probe_pending_rule with startup_breaker_client::check_probe_deadline in startup_breaker_policy::native_startup_probe_deadline
}

pub fn check_probe_backoff() {
    let case_0 = startup_probe_backoff(900);
    let case_1 = startup_probe_backoff(1800);
    let case_2 = startup_probe_backoff(1801);
    let case_3 = startup_probe_backoff(u64::MAX);
    assert(case_0 == 1800 && case_1 == 3600 && case_2 == 3600 && case_3 == 3600); // checks startup_probe_backoff_rule with startup_breaker_client::check_probe_backoff in startup_breaker_policy::native_startup_probe_backoff
}

pub fn check_record_identity() {
    proof { reveal_strlit("boot"); reveal_strlit("other"); reveal_strlit("sandbox"); }
    let case_0 = startup_record_matches(("boot", "sandbox", 7), ("boot", "sandbox", 7));
    let case_1 = startup_record_matches(("boot", "sandbox", 7), ("other", "sandbox", 7));
    let case_2 = startup_record_matches(("boot", "sandbox", 7), ("boot", "other", 7));
    let case_3 = startup_record_matches(("boot", "sandbox", 7), ("boot", "sandbox", 8));
    assert(case_0 && !case_1 && !case_2 && !case_3); // checks startup_record_matches_rule with startup_breaker_client::check_record_identity in startup_breaker_policy::native_startup_record_identity
}

pub fn check_incarnation_identity() {
    proof { reveal_strlit("boot"); reveal_strlit("other"); reveal_strlit("process"); }
    let case_0 = startup_incarnation_matches(("boot", "process", 7), ("boot", "process", 7));
    let case_1 = startup_incarnation_matches(("boot", "process", 7), ("other", "process", 7));
    let case_2 = startup_incarnation_matches(("boot", "process", 7), ("boot", "other", 7));
    let case_3 = startup_incarnation_matches(("boot", "process", 7), ("boot", "process", 8));
    assert(case_0 && !case_1 && !case_2 && !case_3); // checks startup_incarnation_matches_rule with startup_breaker_client::check_incarnation_identity in startup_breaker_policy::native_startup_incarnation_identity
}

pub fn check_delivery_replacement() {
    proof { reveal_strlit("boot"); reveal_strlit("other"); reveal_strlit("process"); }
    let case_0 = startup_replace_delivery(None, ("boot", "process", 7));
    let case_1 = startup_replace_delivery(Some(("boot", "process", 7)), ("boot", "process", 7));
    let case_2 = startup_replace_delivery(Some(("boot", "process", 7)), ("boot", "other", 7));
    let case_3 = startup_replace_delivery(Some(("boot", "process", 7)), ("boot", "other", 6));
    let case_4 = startup_replace_delivery(Some(("boot", "process", 7)), ("boot", "process", 8));
    assert(case_0 && !case_1 && case_2 && !case_3 && case_4); // checks startup_replace_delivery_rule with startup_breaker_client::check_delivery_replacement in startup_breaker_policy::native_startup_delivery_replacement
}

}
