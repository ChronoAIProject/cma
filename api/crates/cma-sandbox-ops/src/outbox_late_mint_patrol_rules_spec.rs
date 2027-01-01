verus! {

pub open spec fn stored_watch_closed_rule(watch: Option<Option<bool>>, closed: bool) -> bool {
    closed <==> watch is None || watch == Some(Some(true))
}

pub open spec fn next_watch_revision_rule(last: Option<i64>, attempts: u64, claim_stored: bool, revision_stored: bool, result: NextWatchRevision) -> bool {
    result == match last {
        Some(last) => if last == i64::MAX { NextWatchRevision::Exhausted } else { NextWatchRevision::Claim((last + 1) as i64) },
        None => if attempts == 0 && !claim_stored && !revision_stored { NextWatchRevision::Claim(1) } else { NextWatchRevision::Missing },
    }
}

pub open spec fn watch_ends_revoked_rule(revoked_keys: usize, targets: Seq<EndedTarget>, result: bool) -> bool {
    result == (revoked_keys > 0 && forall|i: int| 0 <= i < targets.len() ==> (#[trigger] targets[i]).closed)
}

pub open spec fn target_is_empty(target: EmptyTarget) -> bool {
    target.exhausted && target.observed_keys == 0 && target.revoked_keys == 0
}

pub open spec fn watch_ends_exhausted_rule(targets: Seq<EmptyTarget>, result: bool) -> bool {
    result == forall|i: int| 0 <= i < targets.len() ==> target_is_empty(#[trigger] targets[i])
}

pub open spec fn open_places(closed: Seq<bool>, end: int) -> Seq<int>
    decreases end
{
    if end <= 0 {
        Seq::empty()
    } else if closed[end - 1] {
        open_places(closed, end - 1)
    } else {
        open_places(closed, end - 1).push(end - 1)
    }
}

pub open spec fn open_watches_rule(closed: Seq<bool>, result: Seq<usize>) -> bool {
    result.map_values(|place: usize| place as int) =~= open_places(closed, closed.len() as int)
}

}
