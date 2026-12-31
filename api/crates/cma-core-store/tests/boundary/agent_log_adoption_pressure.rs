use cma_core_store::agent_log_segments::adoption_pressure::rules::reaches_entry_trigger;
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
