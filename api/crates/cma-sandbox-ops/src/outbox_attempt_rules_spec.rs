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

pub open spec fn attempt_admission_rule(refused: bool, dead_letter: bool, own_refusal: bool, attempts: i64, result: AttemptAdmission) -> bool {
    match result {
        AttemptAdmission::RefusedDebt => refused && !(dead_letter && own_refusal),
        AttemptAdmission::Exhausted => (refused ==> dead_letter && own_refusal) && attempts == i64::MAX && !dead_letter,
        AttemptAdmission::Admitted => (refused ==> dead_letter && own_refusal) && (attempts == i64::MAX ==> dead_letter),
    }
}

pub open spec fn attempt_end_rule(report: AttemptReport, needs_evidence: bool, revision: i64, attempts: i64, now_ms: i64, result: AttemptEnd) -> bool {
    result == match report {
        AttemptReport::Settled => if needs_evidence { AttemptEnd::NeedsEvidence } else { AttemptEnd::Settled },
        AttemptReport::HomeSettled => AttemptEnd::Settled,
        AttemptReport::Readmitted => AttemptEnd::Pending,
        AttemptReport::Held { reauthorization } => if reauthorization { AttemptEnd::Pending } else { AttemptEnd::HoldReason },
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
