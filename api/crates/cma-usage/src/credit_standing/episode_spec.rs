verus! {

pub open spec fn standing_revision_admitted_rule(
    before: CreditStanding, incoming: StandingEvidence, allowed: bool,
) -> bool {
    allowed <==> incoming.revision > 0
        || (before.highest_revision == 0
            && (before.last.is_some() ==> before.last.unwrap().revision == 0)
            && incoming.state is NotBilled && !incoming.low && !incoming.exhausted_credit
            && incoming.restricted_since_revision.is_none())
}

pub open spec fn exhausted_credit_reason_rule(state: CreditState, reason: &str, exhausted: bool) -> bool {
    exhausted <==> state is Restricted && reason@ == "credits_exhausted"@
}

pub open spec fn unknown_start_rule(standing: CreditStanding, resume: bool, decision: StartDecision) -> bool {
    let restriction = standing.last.is_some() && standing.last.unwrap().state is Restricted;
    let current = restriction && standing.last.unwrap().revision == standing.highest_revision;
    match decision {
        StartDecision::Allow => !restriction,
        StartDecision::Refuse => current && !resume,
        StartDecision::Unavailable => restriction && (!current || resume),
        StartDecision::Refresh => false,
    }
}

pub open spec fn valid_restricted_episode_rule(evidence: StandingEvidence, valid: bool) -> bool {
    valid <==> match evidence.restricted_since_revision {
        Some(entered) => evidence.state is Restricted && 0 < entered <= evidence.revision
            && entered <= i64::MAX,
        None => !(evidence.state is Restricted),
    }
}

pub open spec fn episode_follows_rule(previous: StandingEvidence, incoming: StandingEvidence, allowed: bool) -> bool {
    allowed <==> if previous.revision == incoming.revision {
        previous.restricted_since_revision == incoming.restricted_since_revision
            || (previous.restricted_since_revision.is_none() && previous.state is Restricted)
    } else {
        incoming.restricted_since_revision.is_none()
            || previous.restricted_since_revision == incoming.restricted_since_revision
            || incoming.restricted_since_revision.unwrap() > previous.revision
            || (previous.restricted_since_revision.is_none() && previous.state is Restricted)
    }
}

pub open spec fn pause_episode_rule(enabled: bool, read: StandingRead, now: u64, result: Option<u64>) -> bool {
    let standing = super::read_standing(read);
    let admitted = super::must_pause_rule(enabled, read, now, true);
    match result {
        Some(episode) => admitted && standing.last.unwrap().restricted_since_revision == Some(episode),
        None => !admitted,
    }
}

pub open spec fn exhaustion_notice_rule(
    accepted: StandingUpdate,
    last_service_episode: Option<u64>,
    last_person_notice_ms: Option<u64>,
    now: u64,
    result: Option<u64>,
) -> bool {
    let candidate = if let StandingUpdate::Stored(standing) = accepted {
        let answer = standing.last.unwrap();
        let episode = answer.restricted_since_revision.unwrap();
        if standing.last.is_some() && answer.restricted_since_revision.is_some()
            && answer.exhausted_credit
            && valid_restricted_episode_rule(answer, true)
            && answer.revision == standing.highest_revision
            && answer.observed_at_ms <= now < answer.valid_until_ms
            && (last_service_episode.is_some() ==> episode > last_service_episode.unwrap())
            && (last_person_notice_ms.is_some() ==> now as int >= last_person_notice_ms.unwrap() as int + 86_400_000)
        {
            Some(episode)
        } else {
            None
        }
    } else {
        None
    };
    result == candidate
}

pub open spec fn notice_clock_write_rule(
    candidate: u64, matched_count: u64, upserted: bool, result: Option<u64>,
) -> bool {
    match result {
        Some(episode) => (matched_count == 1 || upserted) && episode == candidate,
        None => matched_count != 1 && !upserted,
    }
}

}
