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


pub open spec fn home_backup_retention_target_rule(
    id: &str, incoming_id: &str, history: Seq<HomeBackup>, selected: &HomeBackupRetention,
    target: Result<HomeBackupRetentionTarget<'_>, HomeBackupError>,
) -> bool {
    if id@ == incoming_id@ {
        target == Ok(HomeBackupRetentionTarget::Incoming)
    } else {
        let has_match = exists |i: int| 0 <= i < history.len() && #[trigger] history[i].id@ == id@;
        if !has_match {
            target == Err(HomeBackupError::Conflict)
        } else {
            exists |i: int| {
                &&& 0 <= i < history.len()
                &&& #[trigger] history[i].id@ == id@
                &&& forall |prior: int| 0 <= prior < i ==> #[trigger] history[prior].id@ != id@
                &&& if history[i].state is Ready && (
                    history[i].retention.class as u8 != selected.class as u8
                    || history[i].retention.expires_at@ != selected.expires_at@
                ) {
                    match target {
                        Ok(HomeBackupRetentionTarget::Replace(row)) => *row == history[i],
                        _ => false,
                    }
                } else {
                    target == Ok(HomeBackupRetentionTarget::Skip)
                }
            }
        }
    }
}

}
