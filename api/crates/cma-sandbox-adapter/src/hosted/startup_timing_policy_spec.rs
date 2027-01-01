verus! {
pub open spec fn startup_outcome_rule(result: Option<bool>, outcome: StartupOutcome) -> bool {
    &&& (outcome == StartupOutcome::Success <==> result == Some(true))
    &&& (outcome == StartupOutcome::Failure <==> result == Some(false))
    &&& (outcome == StartupOutcome::Cancelled <==> result is None)
}

pub open spec fn startup_cancelled_rule(finished: bool, emit: Option<StartupOutcome>) -> bool {
    emit == if finished { None } else { Some(StartupOutcome::Cancelled) }
}

pub open spec fn startup_correlation_label_rule(value: Option<&str>, label: &str) -> bool {
    label@ == match value {
        Some(value) => value@,
        None => "unknown"@,
    }
}
pub open spec fn startup_outcome_label_rule(outcome: StartupOutcome, label: &str) -> bool {
    label@ == match outcome {
        StartupOutcome::Success => "ok"@,
        StartupOutcome::Failure => "error"@,
        StartupOutcome::Cancelled => "cancelled"@,
    }
}
}
