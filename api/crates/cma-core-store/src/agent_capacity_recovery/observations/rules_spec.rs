verus! {

pub open spec fn recovery_driver_failure_rule(command: Option<i32>, result: DriverFailure) -> bool {
    result is Deadline <==> command == Some(50i32)
}

pub open spec fn recovery_preflight_cohort_rule(disposition: ReportedDisposition, result: (Stage, Outcome)) -> bool {
    let continues = disposition is EvidenceRequired || disposition is ContinueOriginalWork;
    let finished = disposition is CleanupOnly || disposition is TerminalPreserved || disposition is NotCapacityFailure;
    &&& (result.0 is Eligible <==> continues) && (result.0 is Skipped <==> finished)
    &&& (result.0 is Blocked <==> !continues && !finished)
    &&& (result.1 is Refused <==> result.0 is Blocked) && (result.1 is Observed <==> !(result.0 is Blocked))
}

pub open spec fn recovery_commit_cohort_rule(
    stage: Stage, commit: ReportedCommit, result: Option<(Stage, Outcome)>,
) -> bool {
    match result {
        None => commit is Unauthorized,
        Some((counted, outcome)) => {
            &&& (outcome is Committed <==> commit is Recorded) && (outcome is KnownAbort <==> commit is KnownAbort)
            &&& (outcome is Unknown <==> commit is Unknown) && (outcome is Refused <==> commit is Failed)
            &&& if commit is Recorded { counted == stage } else { counted is Blocked && !(commit is Unauthorized) }
        },
    }
}

}
