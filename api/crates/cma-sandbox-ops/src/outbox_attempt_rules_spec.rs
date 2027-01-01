verus! {

pub open spec fn holder_to_ask_rule(stored: Option<&str>, member: &str, result: Option<&str>) -> bool {
    match result {
        Some(holder) => stored is Some && holder@ == stored->0@ && holder@.len() > 0 && holder@ != member@,
        None => stored is None || stored->0@.len() == 0 || stored->0@ == member@,
    }
}

pub open spec fn next_debt_revision_rule(last: Option<i64>, result: Option<i64>) -> bool {
    result == match last {
        None => Some(1i64),
        Some(last) => if last == i64::MAX { None } else { Some((last + 1) as i64) },
    }
}

pub open spec fn claim_refusal_rule(discovered: Option<AttemptError>, claimed: Option<AttemptError>, result: Option<AttemptError>) -> bool {
    result == if discovered is Some { discovered } else { claimed }
}

pub open spec fn discovered_invalid_metadata_rule(discovered: Option<AttemptError>, invalid: bool) -> bool {
    invalid <==> discovered == Some(AttemptError::InvalidEnvelope)
}

pub open spec fn attempt_admission_rule(refused: Option<AttemptError>, dead_letter: Option<AttemptError>, attempts: Option<i64>, result: AttemptAdmission) -> bool {
    let own_refusal = refused is None || dead_letter == refused;
    match result {
        AttemptAdmission::RefusedDebt => !own_refusal,
        AttemptAdmission::Exhausted => own_refusal && attempts == Some(i64::MAX) && dead_letter is None,
        AttemptAdmission::Admitted => own_refusal && (attempts == Some(i64::MAX) ==> dead_letter is Some),
    }
}

pub open spec fn attempt_end_rule(report: AttemptReport, unobserved_migration: bool, has_home: bool, revision: i64, attempts: i64, now_ms: i64, result: AttemptEnd) -> bool {
    result == match report {
        AttemptReport::Settled => if unobserved_migration || has_home { AttemptEnd::NeedsEvidence } else { AttemptEnd::Settled },
        AttemptReport::HomeSettled => AttemptEnd::Settled,
        AttemptReport::Readmitted => AttemptEnd::Pending,
        AttemptReport::Held { error } => if error is ReauthorizationRequired { AttemptEnd::Pending } else { AttemptEnd::HoldReason },
        AttemptReport::Repeated { next_at_ms } => if revision == i64::MAX || attempts == i64::MAX - 1 {
            AttemptEnd::Exhausted
        } else if next_at_ms <= now_ms {
            AttemptEnd::RetryTime
        } else {
            AttemptEnd::Pending
        },
        AttemptReport::DeadLetter => AttemptEnd::DeadLetter,
    }
}

pub open spec fn attempt_step_rule(attempts: i64, result: i64) -> bool {
    result as int == if attempts < i64::MAX { 1int } else { 0int }
}

}
