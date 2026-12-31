use super::{
    must_pause, CreditStanding, CreditState, StandingEvidence, StandingRead, StandingUpdate,
    StartDecision,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("episode_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures standing_revision_admitted_rule(before, incoming, allowed)))]
pub fn standing_revision_admitted(before: CreditStanding, incoming: StandingEvidence) -> bool {
    if incoming.revision != 0 {
        return true;
    }
    matches!(incoming.state, CreditState::NotBilled)
        && !incoming.low
        && !incoming.exhausted_credit
        && incoming.restricted_since_revision.is_none()
        && before.highest_revision == 0
        && match before.last {
            Some(previous) => previous.revision == 0,
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(exhausted => ensures exhausted_credit_reason_rule(state, reason, exhausted)))]
pub fn exhausted_credit_reason(state: CreditState, reason: &str) -> bool {
    matches!(state, CreditState::Restricted) && reason == "credits_exhausted"
}

#[cfg_attr(verus_keep_ghost, verus_spec(decision => ensures unknown_start_rule(standing, resume, decision)))]
pub fn unknown_start(standing: CreditStanding, resume: bool) -> StartDecision {
    match standing.last {
        Some(answer) if matches!(answer.state, CreditState::Restricted) => {
            if !resume && answer.revision == standing.highest_revision {
                StartDecision::Refuse
            } else {
                StartDecision::Unavailable
            }
        }
        _ => StartDecision::Allow,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures valid_restricted_episode_rule(evidence, valid)))]
pub fn valid_restricted_episode(evidence: StandingEvidence) -> bool {
    match (evidence.state, evidence.restricted_since_revision) {
        (CreditState::Restricted, Some(entered)) => {
            entered > 0 && entered <= evidence.revision && entered <= i64::MAX as u64
        }
        (CreditState::Normal | CreditState::NotBilled, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures episode_follows_rule(previous, incoming, allowed)))]
pub fn episode_follows(previous: StandingEvidence, incoming: StandingEvidence) -> bool {
    if incoming.revision == previous.revision {
        return previous.restricted_since_revision == incoming.restricted_since_revision
            || (previous.restricted_since_revision.is_none()
                && matches!(previous.state, CreditState::Restricted));
    }
    match incoming.restricted_since_revision {
        Some(entered) => {
            previous.restricted_since_revision == Some(entered)
                || entered > previous.revision
                || (previous.restricted_since_revision.is_none()
                    && matches!(previous.state, CreditState::Restricted))
        }
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_episode_rule(enabled, read, now_ms, result)))]
pub fn pause_episode(enabled: bool, read: StandingRead, now_ms: u64) -> Option<u64> {
    if !must_pause(enabled, read, now_ms) {
        return None;
    }
    if let StandingRead::Refreshed(standing) = read {
        if let Some(answer) = standing.last {
            return answer.restricted_since_revision;
        }
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    exhaustion_notice_rule(accepted, last_service_episode, last_person_notice_ms, now_ms, result)
))]
pub fn exhaustion_notice(
    accepted: StandingUpdate,
    last_service_episode: Option<u64>,
    last_person_notice_ms: Option<u64>,
    now_ms: u64,
) -> Option<u64> {
    let StandingUpdate::Stored(standing) = accepted else {
        return None;
    };
    let Some(answer) = standing.last else {
        return None;
    };
    let Some(episode) = answer.restricted_since_revision else {
        return None;
    };
    if !answer.exhausted_credit
        || !matches!(answer.state, CreditState::Restricted)
        || !valid_restricted_episode(answer)
        || answer.revision != standing.highest_revision
        || answer.observed_at_ms > now_ms
        || now_ms >= answer.valid_until_ms
    {
        return None;
    }
    if let Some(previous) = last_service_episode {
        if episode <= previous {
            return None;
        }
    }
    if let Some(previous) = last_person_notice_ms {
        if now_ms < previous || now_ms - previous < 86_400_000 {
            return None;
        }
    }
    Some(episode)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    notice_clock_write_rule(candidate, matched_count, upserted, result)
))]
pub fn notice_clock_write(candidate: u64, matched_count: u64, upserted: bool) -> Option<u64> {
    if matched_count == 1 || upserted {
        Some(candidate)
    } else {
        None
    }
}
