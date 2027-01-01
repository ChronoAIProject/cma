verus! {

pub open spec fn recovery_commit_result_rule<T, E>(
    resolution: CommitResolution<E>, proposed: T, result: RecoveryCommit<T>,
) -> bool {
    match result {
        RecoveryCommit::Recorded(recorded) => resolution is Committed && recorded == proposed,
        RecoveryCommit::KnownAbort => resolution is Retry,
        RecoveryCommit::Unknown => resolution is Unknown || resolution is Failed,
    }
}

}
