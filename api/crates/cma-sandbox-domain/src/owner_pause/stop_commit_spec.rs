verus! {

pub open spec fn credit_stop_commit_rule<E>(
    write: CreditStopWrite, commit: CreditStopCommit<E>, effect: CreditStopCommitEffect<E>,
) -> bool {
    match effect {
        CreditStopCommitEffect::Notify => commit is Committed,
        CreditStopCommitEffect::Pending => (commit is Retry) || (write is Interrupt && commit is Unknown),
        CreditStopCommitEffect::ConfirmPause(error) => write is Pause && commit == CreditStopCommit::Unknown(error),
        CreditStopCommitEffect::Unavailable(error) => commit == CreditStopCommit::Failed(error),
    }
}

pub open spec fn credit_interrupt_admission_rule(
    staged: bool, pending: bool, effect: CreditInterruptAdmissionEffect,
) -> bool {
    ((effect is Commit) <==> (staged && pending))
        && ((effect is Retain) <==> (!staged || !pending))
}

pub open spec fn credit_interrupt_body_error_rule(
    changed: bool, busy: bool, retryable: bool, route: CreditInterruptBodyError,
) -> bool {
    &&& ((route is Changed) <==> changed)
    &&& ((route is Busy) <==> (!changed && (busy || retryable)))
    &&& ((route is Unavailable) <==> (!changed && !busy && !retryable))
}

}
