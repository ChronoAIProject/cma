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

pub proof fn compare_reflects_less(left: Seq<u8>, right: Seq<u8>, order: Ordering)
    requires cma_types::content_digest::order::cmp_rule(left, right, order),
    ensures (order is Less) <==> cma_types::content_digest::order::lex_less(left, right),
{
    use cma_types::content_digest::order::{first_difference, lex_less, symbol};
    if !(order is Less) && lex_less(left, right) {
        let i = choose|i: int| first_difference(left, right, i);
        if order is Equal {
            assert(left == right);
            assert(symbol(left, i) == symbol(right, i));
        } else {
            let j = choose|j: int| first_difference(right, left, j);
            if i < j {
                assert(symbol(right, i) == symbol(left, i));
            } else if j < i {
                assert(symbol(left, j) == symbol(right, j));
            }
        }
        assert(false);
    }
}

pub open spec fn startup_page_row_rule(
    previous: Option<&[u8]>, id: &[u8], scope: &WorkScope<'_>, shard: u16, allowed: bool,
) -> bool {
    let increasing = previous is None
        || cma_types::content_digest::order::lex_less(previous.unwrap()@, id@);
    if increasing {
        cma_sandbox_domain::placement::bucket_assignment_result(scope.buckets@, shard, allowed)
    } else {
        !allowed
    }
}

pub open spec fn startup_page_end_rule(
    items: usize, limit: u16, last: Option<&str>, next: Option<&str>, allowed: bool,
) -> bool {
    let continuation = next is None || (items > 0 && last is Some && last.unwrap()@ == next.unwrap()@);
    allowed <==> (items as int <= limit as int && continuation)
}

pub open spec fn startup_binding_headroom_rule(
    handles: usize, headroom: Option<usize>, limit: usize,
) -> bool {
    limit == if headroom is Some && handles <= headroom.unwrap() { 8usize } else { 1usize }
}

}
