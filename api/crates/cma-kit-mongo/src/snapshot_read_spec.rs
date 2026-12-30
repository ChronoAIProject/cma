verus! {

pub open spec fn snapshot_batch_rule(
    cursor_id: Option<i64>, rows: usize, limit: i64, valid: bool,
) -> bool {
    valid == (cursor_id == Some(0i64) && rows as int <= limit as int)
}

pub open spec fn snapshot_expiry_rule(command_code: Option<i32>, expired: bool) -> bool {
    expired == (command_code == Some(239i32))
}

} // verus!
