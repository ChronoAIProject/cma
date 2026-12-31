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

pub open spec fn recovery_phase_label_rule(phase: Phase, name: &str) -> bool {
    name@ == match phase {
        Phase::Presence => "presence"@,
        Phase::AdmittedQuery => "admitted_query"@,
        Phase::ExpiredQuery => "expired_query"@,
        Phase::CandidateValidation => "candidate_validation"@,
    }
}

pub open spec fn recovery_stage_label_rule(stage: Stage, name: &str) -> bool {
    name@ == match stage {
        Stage::Scanned => "scanned"@,
        Stage::Eligible => "eligible"@,
        Stage::Admitted => "admitted"@,
        Stage::Completed => "completed"@,
        Stage::Skipped => "skipped"@,
        Stage::Blocked => "blocked"@,
    }
}

pub open spec fn recovery_outcome_label_rule(outcome: Outcome, name: &str) -> bool {
    name@ == match outcome {
        Outcome::Observed => "observed"@,
        Outcome::Committed => "committed"@,
        Outcome::Replay => "replay"@,
        Outcome::Refused => "refused"@,
        Outcome::KnownAbort => "known_abort"@,
        Outcome::Unknown => "unknown"@,
    }
}

}
