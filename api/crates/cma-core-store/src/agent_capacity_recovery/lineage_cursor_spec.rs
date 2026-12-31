verus! {

pub open spec fn recovery_lineage_cursor_rule(previous: Option<&[u8]>, current: &[u8], valid: bool) -> bool {
    valid == match previous {
        None => true,
        Some(prior) => crate::agent_log_segments::writer_projection::rows::key_before(prior@, current@),
    }
}

}
