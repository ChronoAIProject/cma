verus! {

pub open spec fn cleanup_parent_released_rule(
    same_content: bool, reuse_cleanup: bool, released: bool,
) -> bool {
    !released == (!same_content || reuse_cleanup)
}

pub open spec fn cleanup_next_rule(result: CleanupResult, next: CleanupNext) -> bool {
    &&& (next is Commit) == (result is BodyApplied)
    &&& (next is Complete) == (result is Committed)
    &&& (next is Retry) == (result is CommitAborted
        || (result matches CleanupResult::StartFailed { transient } && transient)
        || (result matches CleanupResult::BodyFailed { transient } && transient))
}

pub open spec fn cleanup_aborts_rule(result: CleanupResult, aborts: bool) -> bool {
    aborts == (result is BodyRefused || result is BodyFailed)
}

} // verus!
