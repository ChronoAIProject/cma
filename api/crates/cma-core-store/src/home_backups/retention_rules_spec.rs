verus! {

pub open spec fn home_backup_history_cutoff_rule(seconds: u64, cutoff: u64) -> bool {
    let earliest = if seconds >= 2_592_000 { seconds as int - 2_592_000 } else { 0 };
    let shifted = earliest + 28_800;
    if shifted < 86_400 {
        cutoff == 0
    } else {
        &&& (cutoff as int + 28_800) % 86_400 == 0
        &&& cutoff as int <= earliest < cutoff as int + 86_400
    }
}

pub open spec fn home_backup_history_row_rule(previous_rows: usize, allowed: bool) -> bool {
    allowed == (previous_rows < 4096)
}

pub open spec fn home_backup_history_query_limit_rule(limit: i64) -> bool {
    limit == 4097
}

}
