verus! {

pub open spec fn challenge_headers_observed_rule(challenge: bool, status: Option<u16>, observed: bool) -> bool {
    observed <==> challenge && status is Some && 200 <= status->Some_0 < 300
}

pub open spec fn challenge_failure_retry_rule(challenge: bool, failure: RetryFailure, status: Option<u16>, started: bool, retry: bool) -> bool {
    let admissible = (failure is Deadline && (status is None || status is Some && 200 <= status->Some_0 < 300))
        || (failure is HttpAuthRefused && status == Some(403u16));
    retry <==> started && challenge && admissible
}

pub open spec fn owner_challenge_refusal_rule(protocol: u32, expected_protocol: u32, lease: u64,
    expected_lease: u64, nonce_parsed: bool, refusal: Option<ChallengeRefusal>) -> bool {
    let compatible = protocol == expected_protocol && lease == expected_lease;
    match refusal {
        None => compatible && nonce_parsed,
        Some(ChallengeRefusal::MalformedNonce) => compatible && !nonce_parsed,
        Some(ChallengeRefusal::LeaseMismatch) => protocol == expected_protocol && lease != expected_lease,
        Some(ChallengeRefusal::ProtocolMismatch) => protocol != expected_protocol,
    }
}

pub open spec fn receiver_exchange_rule<Lease, Authority>(lease: Option<Lease>, authority: Option<Authority>, names_agent: bool,
    route: ReceiverExchange<Lease, Authority>) -> bool {
    match route {
        ReceiverExchange::Protected(admitted_lease, admitted_authority) =>
            lease == Some(admitted_lease) && authority == Some(admitted_authority),
        ReceiverExchange::Unscoped => lease is None && authority is None && !names_agent,
        ReceiverExchange::Refused => (lease is Some) != (authority is Some)
            || (lease is None && authority is None && names_agent),
    }
}

pub open spec fn receiver_attempt_nanos_rule(remaining: Option<u128>, result: Option<u64>) -> bool {
    match remaining {
        None => result == Some(6_000_000_000u64),
        Some(nanos) => {
            &&& (result is None <==> nanos == 0)
            &&& (result matches Some(chosen) ==> 0 < chosen <= 3_000_000_000
                && chosen as u128 <= nanos
                && (chosen as u128 == nanos || chosen == 3_000_000_000))
        },
    }
}


pub open spec fn retirement_challenge_failure_rule(observation: RetirementObservation, expanded: bool,
    connection_failed: bool, eligible: bool) -> bool {
    let eligible_http = observation.status is Some && {
        let code = observation.status->Some_0;
        observation.challenge && observation.protocol is None && observation.lease_ms is None
            && ((code == 404 && observation.reason is MissingRoute)
                || (500 <= code < 600 && observation.reason is HttpRefused)
                || (expanded && code == 405 && observation.reason is HttpRefused)
                || (expanded && (code == 401 || code == 403) && observation.reason is HttpAuthRefused))
    };
    let eligible_connection = observation.status is None && expanded && connection_failed;
    eligible <==> eligible_http || eligible_connection
}

pub open spec fn retirement_challenge_timeout_rule(expanded: bool, request_started: bool, eligible: bool) -> bool {
    eligible <==> expanded && request_started
}

pub open spec fn retirement_challenge_seconds_rule(expanded: bool, seconds: u64) -> bool {
    seconds == if expanded { 2u64 } else { 3u64 }
}

pub open spec fn retirement_capture_rule(challenge: bool, status: u16, eligible: bool) -> bool {
    eligible <==> challenge && (status == 404 || 500 <= status < 600)
}

pub open spec fn revoked_lease_evictable_rule(expected: u64, observed: u64, evict: bool) -> bool {
    evict <==> expected == observed
}

pub open spec fn idle_lease_evictable_rule(expected: u64, observed: u64, reference_count: usize, evict: bool) -> bool {
    evict <==> expected == observed && reference_count == 1
}

}
