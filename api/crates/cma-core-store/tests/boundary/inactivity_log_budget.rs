use cma_core_store::sandbox_storage::inactivity_log_budget::rules::*;

#[test]
fn only_live_uncaptured_agent_heads_are_read() {
    assert!(legacy_log_source(true, false));
    assert!(!legacy_log_source(true, true));
    assert!(!legacy_log_source(false, false));
}

#[test]
fn legacy_head_cap_precedes_the_saturated_sum() {
    assert_eq!(record_legacy_head(256, 256, 0, 1), None);
    assert_eq!(record_legacy_head(255, 256, 255, 1), Some(256));
    assert_eq!(record_legacy_head(255, 256, u64::MAX, 1), Some(u64::MAX));
}

#[test]
fn legacy_probe_keeps_the_requested_ids_and_one_extra_row() {
    let ids = ["agent-b", "agent-a"];
    assert_eq!(
        legacy_log_probe(&ids, 256),
        Probe::Read {
            ids: &["agent-b", "agent-a"],
            limit: 257,
            hint: "agent_log_sequence"
        }
    );
    assert_eq!(legacy_log_probe(&ids, 257), Probe::ExpectedRows);
    assert_eq!(legacy_log_probe(&ids[..0], 0), Probe::Empty);
}

#[test]
fn legacy_totals_require_positive_values_before_either_cap_wins() {
    assert_eq!(legacy_log_totals(Some(256), Some(4_194_304)), Totals::Fits);
    assert_eq!(legacy_log_totals(Some(256), Some(4_194_305)), Totals::Bytes);
    assert_eq!(legacy_log_totals(Some(257), Some(4_194_305)), Totals::Rows);
    assert_eq!(legacy_log_totals(Some(257), None), Totals::Invalid);
    assert_eq!(legacy_log_totals(Some(257), Some(0)), Totals::Invalid);
    assert_eq!(
        legacy_log_totals(Some(-1), Some(4_194_305)),
        Totals::Invalid
    );
}
