verus! {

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

}
