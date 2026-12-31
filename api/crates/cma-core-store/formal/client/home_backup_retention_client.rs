use cma_core_store::home_backups::retention_rules::*;
use vstd::prelude::*;

verus! {

fn check_home_backup_history_cutoff(seconds: u64) {
    let cutoff = home_backup_history_cutoff(seconds);
    let pre_boundary = home_backup_history_cutoff(2_649_599);
    let boundary = home_backup_history_cutoff(2_649_600);
    let within = home_backup_history_cutoff(2_736_011);
    assert(cutoff <= seconds && pre_boundary == 0 && boundary == 57_600 && within == 144_000); // checks home_backup_history_cutoff_rule with check_home_backup_history_cutoff in home_backup_retention::history_includes_the_complete_first_singapore_day
}

fn check_home_backup_history_row(previous_rows: usize) {
    let allowed = home_backup_history_row_allowed(previous_rows);
    let last = home_backup_history_row_allowed(4095);
    let too_many = home_backup_history_row_allowed(4096);
    assert((allowed ==> previous_rows < 4096) && last && !too_many); // checks home_backup_history_row_rule with check_home_backup_history_row in home_backup_retention::history_refuses_the_first_row_past_4096
}

fn check_home_backup_history_query_limit() {
    let limit = home_backup_history_query_limit();
    assert(limit == 4097); // checks home_backup_history_query_limit_rule with check_home_backup_history_query_limit in home_backup_retention::history_query_observes_one_over_the_bound
}

}
