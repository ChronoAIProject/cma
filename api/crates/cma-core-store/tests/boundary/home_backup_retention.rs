use cma_core_store::home_backups::retention_rules::{
    home_backup_history_cutoff, home_backup_history_query_limit, home_backup_history_row_allowed,
};

#[test]
fn history_includes_the_complete_first_singapore_day() {
    assert_eq!(home_backup_history_cutoff(0), 0);
    assert_eq!(home_backup_history_cutoff(2_649_599), 0);
    assert_eq!(home_backup_history_cutoff(2_649_600), 57_600);
    assert_eq!(home_backup_history_cutoff(2_736_011), 144_000);
    let earliest = u64::MAX - 30 * 86_400;
    let original_cutoff = ((earliest + 8 * 3600) / 86_400 * 86_400) - 8 * 3600;
    assert_eq!(home_backup_history_cutoff(u64::MAX), original_cutoff);
}

#[test]
fn history_refuses_the_first_row_past_4096() {
    assert!(home_backup_history_row_allowed(0));
    assert!(home_backup_history_row_allowed(4095));
    assert!(!home_backup_history_row_allowed(4096));
    assert!(!home_backup_history_row_allowed(4097));
}

#[test]
fn history_query_observes_one_over_the_bound() {
    assert_eq!(home_backup_history_query_limit(), 4097);
}
