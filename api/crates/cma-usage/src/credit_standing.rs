//! Decisions on authenticated NyxID credit standing, scoped to the stored payer.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credit_standing_spec.rs");
mod episode;
pub use episode::{
    episode_follows, exhausted_credit_reason, exhaustion_notice, notice_clock_write, pause_episode,
    standing_revision_admitted, unknown_start, valid_restricted_episode,
};
#[cfg(verus_keep_ghost)]
pub use episode::{
    episode_follows_rule, exhausted_credit_reason_rule, exhaustion_notice_rule,
    notice_clock_write_rule, pause_episode_rule,
    standing_revision_admitted_rule, unknown_start_rule, valid_restricted_episode_rule,
};

#[cfg(feature = "nyxid-standing")]
mod nyxid;
#[cfg(feature = "nyxid-standing")]
pub use nyxid::{NyxIdStandingAnswer, NyxIdStandingClient, NyxIdStandingError};

pub mod storage_rules;

#[cfg(feature = "reporting")]
mod store;
#[cfg(feature = "reporting")]
pub use store::{
    CreditStandingStore, CreditStandingStoreError, LowStandingOwner, LowStandingPage,
    PendingStandingPage, StagedExhaustionNotice, CREDIT_STANDING_COLLECTION,
};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditState {
    NotBilled,
    Normal,
    Restricted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StandingEvidence {
    pub revision: u64,
    pub restricted_since_revision: Option<u64>,
    pub exhausted_credit: bool,
    pub observed_at_ms: u64,
    pub valid_until_ms: u64,
    pub state: CreditState,
    pub low: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StandingResponseIdentity<'a> {
    pub service: &'a str,
    pub issuer: &'a str,
    pub payer: &'a str,
}

/// Interpret only a response belonging to the requested personal payer and service.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures standing_response_rule(expected, actual, schema, kind, funding, reason, low, result)))]
pub fn bind_standing_response(
    expected: StandingResponseIdentity<'_>,
    actual: StandingResponseIdentity<'_>,
    schema: u32,
    kind: &str,
    funding: &str,
    reason: &str,
    low: bool,
) -> Option<CreditState> {
    if schema != 1
        || kind != "user"
        || actual.service != expected.service
        || actual.issuer != expected.issuer
        || actual.payer != expected.payer
    {
        return None;
    }
    if reason == "not_billed" {
        return if funding == "normal" && !low {
            Some(CreditState::NotBilled)
        } else {
            None
        };
    }
    if funding == "normal" {
        Some(CreditState::Normal)
    } else if funding == "restricted" {
        Some(CreditState::Restricted)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CreditStanding {
    pub highest_revision: u64,
    pub last: Option<StandingEvidence>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StandingUpdate {
    Stored(CreditStanding),
    Stale,
    Conflicting,
    Invalid,
}

/// Persist a signed revision hint before acknowledging it. Never invent a decision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures standing_hint_rule(before, revision, result)))]
pub fn observe_hint(before: CreditStanding, revision: u64) -> CreditStanding {
    CreditStanding {
        highest_revision: before.highest_revision.max(revision),
        last: before.last,
    }
}

/// A positive signed hint remains pending until a successful answer covers it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_pending_rule(standing, result)))]
pub fn refresh_pending(standing: CreditStanding) -> bool {
    let covered = match standing.last {
        Some(answer) => answer.revision,
        None => 0,
    };
    standing.highest_revision > covered
}

/// A same-revision refresh must retain the same standing decision and low flag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures standing_update_rule(before, incoming, now_ms, result)))]
pub fn observe_answer(
    before: CreditStanding,
    incoming: StandingEvidence,
    now_ms: u64,
) -> StandingUpdate {
    if !standing_revision_admitted(before, incoming)
        || incoming.observed_at_ms > now_ms
        || incoming.valid_until_ms <= incoming.observed_at_ms
        || incoming.valid_until_ms - incoming.observed_at_ms > 300_000
        || incoming.valid_until_ms <= now_ms
        || (matches!(incoming.state, CreditState::NotBilled) && incoming.low)
        || (incoming.exhausted_credit && !matches!(incoming.state, CreditState::Restricted))
        || !valid_restricted_episode(incoming)
    {
        return StandingUpdate::Invalid;
    }
    if incoming.revision < before.highest_revision {
        return StandingUpdate::Stale;
    }
    if let Some(previous) = before.last {
        if incoming.revision < previous.revision {
            return StandingUpdate::Stale;
        }
        if !episode::episode_follows(previous, incoming) {
            return StandingUpdate::Conflicting;
        }
        if incoming.revision == previous.revision {
            if (incoming.state as u8) != (previous.state as u8)
                || incoming.low != previous.low
                || (previous.restricted_since_revision.is_some()
                    && incoming.exhausted_credit != previous.exhausted_credit)
            {
                return StandingUpdate::Conflicting;
            }
            if incoming.observed_at_ms < previous.observed_at_ms {
                return StandingUpdate::Stale;
            }
        }
    }
    StandingUpdate::Stored(CreditStanding {
        highest_revision: incoming.revision,
        last: Some(incoming),
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StandingRead {
    Cached(CreditStanding),
    Refreshed(CreditStanding),
    Unknown(CreditStanding),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartDecision {
    Allow,
    Refresh,
    Refuse,
    Unavailable,
}

/// Refresh a restriction before refusing a new request, even for a stopped owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures may_start_rule(enabled, read, now_ms, resume, result)))]
pub fn may_start(enabled: bool, read: StandingRead, now_ms: u64, resume: bool) -> StartDecision {
    if !enabled {
        return StartDecision::Allow;
    }
    if let StandingRead::Unknown(standing) = read {
        return unknown_start(standing, resume);
    }
    let (standing, tried) = match read {
        StandingRead::Cached(standing) => (standing, false),
        StandingRead::Refreshed(standing) | StandingRead::Unknown(standing) => (standing, true),
    };
    let Some(last) = standing.last else {
        if !tried {
            return StartDecision::Refresh;
        }
        return if standing.highest_revision == 0 && !resume {
            StartDecision::Allow
        } else {
            StartDecision::Unavailable
        };
    };
    if last.revision != standing.highest_revision {
        return if tried {
            StartDecision::Unavailable
        } else {
            StartDecision::Refresh
        };
    }
    let fresh = last.observed_at_ms <= now_ms && now_ms < last.valid_until_ms;
    match read {
        StandingRead::Refreshed(_) if fresh => {
            if matches!(last.state, CreditState::Restricted) {
                StartDecision::Refuse
            } else {
                StartDecision::Allow
            }
        }
        StandingRead::Cached(_) => {
            if fresh && !resume && !matches!(last.state, CreditState::Restricted) {
                StartDecision::Allow
            } else {
                StartDecision::Refresh
            }
        }
        StandingRead::Refreshed(_) | StandingRead::Unknown(_) => StartDecision::Unavailable,
    }
}

/// A fresh, effective restricted answer alone authorizes a stop.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures must_pause_rule(enabled, read, now_ms, result)))]
pub fn must_pause(enabled: bool, read: StandingRead, now_ms: u64) -> bool {
    if !enabled {
        return false;
    }
    let StandingRead::Refreshed(standing) = read else {
        return false;
    };
    let Some(last) = standing.last else {
        return false;
    };
    matches!(last.state, CreditState::Restricted)
        && last.revision == standing.highest_revision
        && last.observed_at_ms <= now_ms
        && now_ms < last.valid_until_ms
        && now_ms - last.observed_at_ms <= 10_000
        && valid_restricted_episode(last)
}

/// An effective billed low marker moves the owner onto the paced minute lane.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures low_checkpoint_rule(standing, now_ms, result)))]
pub fn low_checkpoint(standing: CreditStanding, now_ms: u64) -> bool {
    let Some(last) = standing.last else {
        return false;
    };
    last.revision == standing.highest_revision
        && last.observed_at_ms <= now_ms
        && now_ms < last.valid_until_ms
        && !matches!(last.state, CreditState::NotBilled)
        && last.low
}

#[cfg(test)]
mod tests;
