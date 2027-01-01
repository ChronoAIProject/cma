use cma_core_store::agent_log_segments::adoption_pressure::rules::{
    bytes_below_trigger, measures_current_history, reaches_entry_trigger, MeasuredHistory,
};
use layer2_core::sandbox::store::NORMAL_AGENT_LOG_ENTRIES;

#[test]
fn adoption_starts_at_the_inclusive_entry_trigger() {
    let trigger = NORMAL_AGENT_LOG_ENTRIES * 3 / 4;
    assert_eq!(trigger, 7_500);
    assert!(!reaches_entry_trigger(7_498, 1, trigger));
    assert!(reaches_entry_trigger(7_499, 1, trigger));
    assert!(reaches_entry_trigger(7_500, 0, trigger));
    assert!(reaches_entry_trigger(u64::MAX, 1, trigger));
}

#[test]
fn a_stored_size_needs_the_exact_revision_and_history() {
    let measured = MeasuredHistory {
        revision: 4,
        head: 9,
        entries: 9,
    };
    assert!(measures_current_history(measured, 4, 9));
    assert!(!measures_current_history(measured, 5, 9));
    assert!(!measures_current_history(measured, 4, 10));
    let gap = MeasuredHistory {
        entries: 8,
        ..measured
    };
    assert!(!measures_current_history(gap, 4, 9));
}

#[test]
fn encoded_rows_stage_at_the_inclusive_byte_trigger() {
    assert_eq!(bytes_below_trigger(60, 39, 100), Some(99));
    assert_eq!(bytes_below_trigger(60, 40, 100), None);
    assert_eq!(bytes_below_trigger(99, 0, 100), Some(99));
    assert_eq!(bytes_below_trigger(100, 0, 100), None);
    assert_eq!(bytes_below_trigger(usize::MAX, usize::MAX, 100), None);
}
