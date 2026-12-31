use cma_sandbox_domain::migration_window::migration_window_is_current;

#[test]
fn migration_window_uses_the_supplied_instant_and_exact_width() {
    assert!(migration_window_is_current(0, 30_000, 0));
    assert!(migration_window_is_current(0, 30_000, 30_000));
    assert!(!migration_window_is_current(0, 30_001, 0));
    assert!(!migration_window_is_current(10, 11, 9));
    assert!(!migration_window_is_current(10, 11, 12));
    assert!(!migration_window_is_current(11, 10, 10));
    assert!(!migration_window_is_current(i64::MIN, i64::MAX, 0));
    assert!(migration_window_is_current(i64::MIN, i64::MIN, i64::MIN));
}
