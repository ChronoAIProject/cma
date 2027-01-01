use cma_sandbox_adapter::startup_breaker_policy::*;

#[test]
fn native_startup_restart_floor() {
    assert_eq!(startup_restart_limit(2), false);
    assert_eq!(startup_restart_limit(3), true);
    assert_eq!(startup_restart_limit(u32::MAX), true);
}

#[test]
fn native_startup_recovery_history_window() {
    assert_eq!(startup_recovery_history(2, 85_000_000_000), false);
    assert_eq!(startup_recovery_history(3, 0), false);
    assert_eq!(startup_recovery_history(3, 1), true);
    assert_eq!(startup_recovery_history(3, 119_999_999_999), true);
    assert_eq!(startup_recovery_history(3, 120_000_000_000), false);
}

#[test]
fn native_startup_record_capacity() {
    assert_eq!(startup_record_eviction(1023, false), false);
    assert_eq!(startup_record_eviction(1024, false), true);
    assert_eq!(startup_record_eviction(1024, true), false);
}

#[test]
fn native_startup_boot_replacement() {
    assert_eq!(startup_boot_replaced(None, "boot"), false);
    assert_eq!(startup_boot_replaced(Some("boot"), "boot"), false);
    assert_eq!(startup_boot_replaced(Some("other"), "boot"), true);
}

#[test]
fn native_startup_delivery_observation() {
    assert_eq!(
        startup_evidence_needed("boot", "boot", false, ("process", 5), ("process", 5)),
        false
    );
    assert_eq!(
        startup_evidence_needed("boot", "boot", false, ("process", 5), ("process", 6)),
        true
    );
    assert_eq!(
        startup_evidence_needed("boot", "boot", false, ("process", 5), ("other", 5)),
        true
    );
    assert_eq!(
        startup_evidence_needed("boot", "other", false, ("process", 5), ("other", 6)),
        false
    );
    assert_eq!(
        startup_evidence_needed("boot", "boot", true, ("process", 5), ("other", 6)),
        false
    );
}

#[test]
fn native_startup_waiting_observation() {
    assert_eq!(
        startup_waiting_matches("boot", "boot", false, "process", "process"),
        true
    );
    assert_eq!(
        startup_waiting_matches("other", "boot", false, "process", "process"),
        false
    );
    assert_eq!(
        startup_waiting_matches("boot", "boot", true, "process", "process"),
        false
    );
    assert_eq!(
        startup_waiting_matches("boot", "boot", false, "process", "other"),
        false
    );
}

#[test]
fn native_startup_pending_delivery() {
    assert_eq!(startup_delivery_pending(None), false);
    assert_eq!(startup_delivery_pending(Some(false)), true);
    assert_eq!(startup_delivery_pending(Some(true)), false);
}

#[test]
fn native_startup_fast_failure_window() {
    assert_eq!(
        startup_fast_failure("process", "process", true, 120_000_000_000),
        true
    );
    assert_eq!(
        startup_fast_failure("process", "process", true, 120_000_000_001),
        false
    );
    assert_eq!(startup_fast_failure("process", "process", true, -1), true);
    assert_eq!(startup_fast_failure("process", "process", false, 1), false);
    assert_eq!(startup_fast_failure("process", "other", true, 1), false);
}

#[test]
fn native_startup_failure_opening() {
    assert_eq!(startup_count_failure(1, false, false), (2, false));
    assert_eq!(startup_count_failure(2, false, false), (3, true));
    assert_eq!(startup_count_failure(0, true, false), (1, true));
    assert_eq!(startup_count_failure(0, true, true), (1, false));
    assert_eq!(
        startup_count_failure(u32::MAX, false, true),
        (u32::MAX, false)
    );
}

#[test]
fn native_startup_probe_deadline() {
    assert_eq!(startup_probe_pending(None), false);
    assert_eq!(startup_probe_pending(Some(0)), false);
    assert_eq!(startup_probe_pending(Some(1)), true);
}

#[test]
fn native_startup_probe_backoff() {
    assert_eq!(startup_probe_backoff(900), 1800);
    assert_eq!(startup_probe_backoff(1800), 3600);
    assert_eq!(startup_probe_backoff(1801), 3600);
    assert_eq!(startup_probe_backoff(u64::MAX), 3600);
}

#[test]
fn native_startup_record_identity() {
    assert_eq!(
        startup_record_matches(("boot", "sandbox", 7), ("boot", "sandbox", 7)),
        true
    );
    assert_eq!(
        startup_record_matches(("boot", "sandbox", 7), ("other", "sandbox", 7)),
        false
    );
    assert_eq!(
        startup_record_matches(("boot", "sandbox", 7), ("boot", "other", 7)),
        false
    );
    assert_eq!(
        startup_record_matches(("boot", "sandbox", 7), ("boot", "sandbox", 8)),
        false
    );
}

#[test]
fn native_startup_incarnation_identity() {
    assert_eq!(
        startup_incarnation_matches(("boot", "process", 7), ("boot", "process", 7)),
        true
    );
    assert_eq!(
        startup_incarnation_matches(("boot", "process", 7), ("other", "process", 7)),
        false
    );
    assert_eq!(
        startup_incarnation_matches(("boot", "process", 7), ("boot", "other", 7)),
        false
    );
    assert_eq!(
        startup_incarnation_matches(("boot", "process", 7), ("boot", "process", 8)),
        false
    );
}

#[test]
fn native_startup_delivery_replacement() {
    assert_eq!(startup_replace_delivery(None, ("boot", "process", 7)), true);
    assert_eq!(
        startup_replace_delivery(Some(("boot", "process", 7)), ("boot", "process", 7)),
        false
    );
    assert_eq!(
        startup_replace_delivery(Some(("boot", "process", 7)), ("boot", "other", 7)),
        true
    );
    assert_eq!(
        startup_replace_delivery(Some(("boot", "process", 7)), ("boot", "other", 6)),
        false
    );
    assert_eq!(
        startup_replace_delivery(Some(("boot", "process", 7)), ("boot", "process", 8)),
        true
    );
}
