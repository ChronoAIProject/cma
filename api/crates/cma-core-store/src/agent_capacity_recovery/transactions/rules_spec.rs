verus! {

pub open spec fn recovery_admission_switch_rule(enabled: bool, open: Result<(), Closed>) -> bool {
    match open {
        Ok(_) => enabled,
        Err(_) => !enabled,
    }
}

pub open spec fn recovery_accepted_answer_rule<T>(stored: Option<T>, answer: Accepted<T>) -> bool {
    match answer {
        Accepted::Recorded(value) => stored == Some(value),
        Accepted::Unknown => stored is None,
    }
}

pub open spec fn recovery_claim_answer_rule<T>(commit: RecoveryCommit<T>, unknown: T, answer: Result<T, Aborted>) -> bool {
    match commit {
        RecoveryCommit::Recorded(claim) => answer == Ok::<T, Aborted>(claim),
        RecoveryCommit::Unknown => answer == Ok::<T, Aborted>(unknown),
        RecoveryCommit::KnownAbort => answer is Err,
    }
}

pub open spec fn recovery_repeated_completion_rule(phase: ResultPhase, recorded: bool, repeated: bool) -> bool {
    repeated == (recorded && phase is Completed)
}

} // verus!
