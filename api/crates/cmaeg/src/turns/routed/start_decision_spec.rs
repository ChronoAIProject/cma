verus! {
pub(super) open spec fn start_action_is<T, R>(
    evidence: StartEvidence<T, R>,
    exact_replay: bool,
    recovering: bool,
    action: StartAction<T, R>,
) -> bool {
    // A definitive result wins over uncertainty from any previous attempt.
    &&& (action is Settle <==> evidence is Accepted)
    &&& (action is Refuse <==> evidence is Rejected)
    &&& (action is Retry <==> evidence is NotAccepted && !recovering)
    &&& (action == StartAction::RetryUnconfirmed(None) <==> evidence is Unknown && exact_replay)
    // A no-admission result for this attempt cannot clear earlier uncertainty.
    &&& ((match action { StartAction::RetryUnconfirmed(Some(_)) => true, _ => false })
        <==> evidence is NotAccepted && recovering && exact_replay)
    &&& (action is RetainUnconfirmed <==>
        !exact_replay && (evidence is Unknown || evidence is NotAccepted && recovering))
    &&& (match action {
        StartAction::Settle(receipt) => evidence == StartEvidence::Accepted(receipt),
        StartAction::Refuse(code) => evidence == StartEvidence::Rejected(code),
        StartAction::Retry(value) | StartAction::RetryUnconfirmed(Some(value)) =>
            evidence == StartEvidence::NotAccepted(value),
        _ => true,
    })
}

pub(super) open spec fn retry_delay_is(
    eligible: bool,
    retry_at: Option<i64>,
    now: i64,
    delay: Option<u64>,
) -> bool {
    match retry_at {
        Some(at) if eligible && at > now => {
            let remaining = at as int - now as int;
            let bounded = if remaining > i64::MAX as int { i64::MAX as int } else { remaining };
            match delay { Some(value) => value as int == bounded, None => false }
        },
        _ => delay is None,
    }
}

pub(super) open spec fn retry_record_is(
    retry_at: Option<i64>,
    busy_deadline: i64,
    retain_uncertainty: bool,
    record: RetryRecord,
) -> bool {
    let within_budget = match retry_at { Some(at) => at <= busy_deadline, None => false };
    &&& (record is Unconfirmed <==> retain_uncertainty)
    &&& (record is Prepared <==> !retain_uncertainty && within_budget)
    &&& (record is Exhausted <==> !retain_uncertainty && !within_budget)
    &&& (match record {
        RetryRecord::Unconfirmed(at) =>
            retry_at == Some(at) || retry_at is None && at == i64::MAX,
        RetryRecord::Prepared(at) => retry_at == Some(at),
        RetryRecord::Exhausted => true,
    })
}
}
