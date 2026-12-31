verus! {

pub open spec fn keyed_start_end_rule<R>(fault: DriverFault, refusal: Option<R>, end: StartEnd<R>) -> bool {
    match end {
        StartEnd::Again => !fault.unknown && fault.transient,
        StartEnd::Refuse(refused) => !fault.unknown && !fault.transient && refusal == Some(refused),
        StartEnd::Keep => fault.unknown || !fault.transient && refusal is None,
    }
}

pub open spec fn keyed_step_end_rule(step: Step, fault: StepFault, end: StepEnd) -> bool {
    match fault {
        StepFault::Driver(fault) => {
            &&& end is Keep <==> fault.unknown
            &&& end is Again <==> !fault.unknown && fault.transient
        },
        StepFault::Conflict => end == if step is Publish { StepEnd::Again } else { StepEnd::Refuse },
        StepFault::Refused => end is Refuse,
    }
}

pub open spec fn keyed_commit_end_rule<R, D>(sent: Sent<R, D>, end: CommitEnd<R, D>) -> bool {
    match sent {
        Sent::Answered(CommitResolution::Committed) => end is Stored,
        Sent::Answered(CommitResolution::Retry(_)) => end is Again,
        Sent::Answered(CommitResolution::Unknown(_)) => end is ReadBack,
        Sent::Answered(CommitResolution::Failed(error)) => end == CommitEnd::<R, D>::Keep(error),
        Sent::Aborted(refusal) => end == CommitEnd::<R, D>::Refuse(refusal),
        Sent::Unacknowledged(error) => end == CommitEnd::<R, D>::Keep(error),
    }
}

}
