verus! {

pub open spec fn followup_member_named_rule(member: &str, named: bool) -> bool {
    named == (member@.len() > 0)
}

pub open spec fn followup_target_rule(
    status: SandboxStatus, target: Option<&str>, pending: Option<&str>,
) -> bool {
    &&& (pending is Some) == (status is Active && target is Some)
    &&& pending is Some ==> pending == target
}

pub open spec fn followup_owner_epoch_rule(stored: StoredOwnerEpoch, epoch: Option<u64>) -> bool {
    &&& (epoch is Some) == (stored is Missing || (stored matches StoredOwnerEpoch::Signed(value) && value >= 1))
    &&& epoch matches Some(owner) ==> owner as int == (match stored {
        StoredOwnerEpoch::Signed(value) => value as int,
        _ => 1int,
    })
}

pub open spec fn followup_attempt_rule(started: usize, allowed: bool) -> bool {
    !allowed == (started >= 3)
}

pub open spec fn followup_next_rule(result: FollowupResult, next: FollowupNext) -> bool {
    &&& (next is Commit) == (result is Staged)
    &&& (next is Complete) == (result is Committed)
    &&& (next is Confirm) == (result is CommitUnknown)
    &&& (next is NotPending) == (result is NotPending)
    &&& (next is Defer) == (result matches FollowupResult::StageRefused(refusal) && !(refusal is Other))
    &&& (next is Retry) == (result is CommitAborted
        || (result matches FollowupResult::StartFailed { transient } && transient)
        || (result matches FollowupResult::StageFailed { transient } && transient))
}

pub open spec fn followup_aborts_rule(result: FollowupResult, aborts: bool) -> bool {
    !aborts == (result is StartFailed || result is Staged || result is Committed
        || result is CommitAborted || result is CommitUnknown || result is CommitUnresolved)
}

} // verus!
