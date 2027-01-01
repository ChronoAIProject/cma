verus! {

pub open spec fn capture_window_rule(
    before_revision: u64, after_revision: u64, after_seq: u64, through_seq: u64,
    max_entries: u64, accepted: bool,
) -> bool {
    accepted == (before_revision < after_revision <= before_revision as int + 64
        && after_seq < through_seq <= after_seq as int + max_entries)
}

pub open spec fn captured_turn_rule(
    turn: u64, last_seq: u64, active_turn: Option<u64>, accepted: bool,
) -> bool {
    let end = match active_turn {
        Some(active) if active < last_seq => active,
        _ => last_seq,
    };
    accepted == (1 <= turn <= end)
}

pub open spec fn captured_batch_rule(
    before_revision: u64, after_revision: u64, after_seq: u64, through_seq: u64,
    count: u64, max_entries: u64, accepted: bool,
) -> bool {
    accepted == (before_revision < after_revision <= before_revision as int + 64
        && through_seq as int - after_seq as int == count && count <= max_entries)
}

pub open spec fn captured_row_rule(
    agent: &str, row_agent: &str, after_seq: u64, offset: u64,
    row_seq: u64, appended_at: &str, accepted: bool,
) -> bool {
    accepted == (row_agent@ == agent@ && appended_at@.len() > 0
        && row_seq == after_seq as int + offset as int + 1)
}

}
