use cma_core_store::home_backups::retention_rules::*;
use cma_sandbox_domain::home_backup::{HomeBackup, HomeBackupError, HomeBackupRetention};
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


fn check_home_backup_retention_target(
    history: &[HomeBackup], selected: &HomeBackupRetention,
)
    requires
        history@.len() == 1,
        history@[0].id@ == "older"@,
        history@[0].state is Ready,
        history@[0].retention.expires_at@ != selected.expires_at@,
{
    proof {
        reveal_strlit("incoming");
        reveal_strlit("older");
        reveal_strlit("absent");
    }
    let incoming = home_backup_retention_target("incoming", "incoming", history, selected);
    let missing = home_backup_retention_target("absent", "incoming", history, selected);
    let replace = home_backup_retention_target("older", "incoming", history, selected);
    assert(incoming == Ok(HomeBackupRetentionTarget::Incoming) && missing == Err(HomeBackupError::Conflict) && match replace { Ok(HomeBackupRetentionTarget::Replace(row)) => *row == history@[0], _ => false }); // checks home_backup_retention_target_rule with check_home_backup_retention_target in home_backup_retention::only_changed_ready_rows_are_rewritten
}

}
