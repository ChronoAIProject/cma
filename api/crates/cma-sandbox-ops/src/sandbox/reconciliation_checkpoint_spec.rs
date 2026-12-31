verus! {

pub open spec fn reconciliation_checkpoint_read_rule(
    stored_revision: u64,
    placement_revision: u64,
    position: StoredPosition<'_>,
    read: CheckpointRead<'_>,
) -> bool {
    let current = stored_revision == placement_revision;
    let after = match position {
        StoredPosition::Text(text) if text@.len() > 0 => Some(text@),
        _ => None,
    };
    match read {
        CheckpointRead::Beginning => stored_revision < placement_revision,
        CheckpointRead::Conflict => stored_revision > placement_revision,
        CheckpointRead::After(cursor) => current && after == Some(cursor@),
        CheckpointRead::Complete => current && position is Null,
        CheckpointRead::Corrupt => current && !(position is Null) && after is None,
    }
}

pub open spec fn reconciliation_checkpoint_advance_rule(
    scope: &WorkScope<'_>,
    previous: Option<ScopedCursor<&[u8]>>,
    next: Option<ScopedCursor<&[u8]>>,
    allowed: bool,
) -> bool {
    let current = previous is None || previous.unwrap().placement_revision == scope.placement_revision;
    let later = next is None || {
        let successor = next.unwrap();
        &&& successor.placement_revision == scope.placement_revision
        &&& successor.after@.len() > 0
        &&& (previous is None || cma_types::content_digest::order::lex_less(
            previous.unwrap().after@, successor.after@))
    };
    allowed <==> (current && later)
}

pub open spec fn reconciliation_checkpoint_written_rule(matched_count: u64, confirmed: bool) -> bool {
    confirmed <==> (matched_count == 1)
}

pub open spec fn reconciliation_scope_rule(
    expected: &WorkScope<'_>, observed: &WorkScope<'_>, current: bool,
) -> bool {
    current <==> ((expected.member_instance_id@, expected.protocol, expected.placement_revision, expected.buckets@)
        == (observed.member_instance_id@, observed.protocol, observed.placement_revision, observed.buckets@))
}

}
