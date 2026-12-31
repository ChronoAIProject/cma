//! Who may generate, retry, complete or replace the automatic title of an Agent.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("title_custody_spec.rs");

/// The title that an Agent holds now.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldTitle {
    Missing,
    Fallback,
    Final,
}

/// What is retained about the one provider call that may generate the title.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleEffectHold {
    /// The record predates retained provider evidence.
    Untracked,
    Ready,
    /// An earlier writer attempted generation and retained no evidence.
    Unknown,
    /// A call was started and has no retained result.
    Unresolved,
    Accepted,
}

// Rule — A provider call without a retained result has an unknown outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(unknown =>
    ensures title_effect_unknown_rule(effect, unknown),
))]
pub fn title_effect_unknown(effect: TitleEffectHold) -> bool {
    matches!(
        effect,
        TitleEffectHold::Unknown | TitleEffectHold::Unresolved
    )
}

// Rule — An accepted effect permits only its own generated title, and every other tracked effect permits only the fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(permitted =>
    ensures title_effect_permits_rule(effect, generated, fallback, same_title, permitted),
))]
pub fn title_effect_permits(
    effect: TitleEffectHold,
    generated: bool,
    fallback: bool,
    same_title: bool,
) -> bool {
    match effect {
        TitleEffectHold::Untracked => true,
        TitleEffectHold::Accepted => generated && same_title,
        TitleEffectHold::Ready | TitleEffectHold::Unknown | TitleEffectHold::Unresolved => fallback,
    }
}

/// The retained facts that decide whether an Agent still needs a title.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TitleWork {
    pub title: HeldTitle,
    pub effect: TitleEffectHold,
    /// The first turn is complete, so a title can be derived from it.
    pub transcript: bool,
    pub settled: bool,
    /// The retry delay of the last attempt has passed.
    pub due: bool,
    pub attempts: u32,
}

// Rule — An Agent is a title candidate while it has no final title, unsettled due work and a complete first turn, and an unknown effect admits it only without a title.
#[cfg_attr(verus_keep_ghost, verus_spec(candidate =>
    ensures title_candidate_rule(work, candidate),
))]
pub fn title_candidate(work: TitleWork) -> bool {
    !matches!(work.title, HeldTitle::Final)
        && (!title_effect_unknown(work.effect) || matches!(work.title, HeldTitle::Missing))
        && !work.settled
        && work.due
        && work.transcript
}

/// The unexpired claim that already holds title authority.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveTitleClaim {
    None,
    Same,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleClaimPlan {
    Refuse,
    /// Return the claim that this request already holds.
    Replay,
    /// Store only the fallback. No model call is allowed.
    FallbackOnly,
    Generate {
        attempts: u32,
    },
}

// Rule — One live claim holds title authority. A new claim may generate only below the attempt limit with a known effect, and an accepted effect needs no further attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures title_claim_plan_rule(work, live, limit, plan),
))]
pub fn title_claim_plan(work: TitleWork, live: LiveTitleClaim, limit: u32) -> TitleClaimPlan {
    if matches!(work.title, HeldTitle::Final) || !work.transcript {
        return TitleClaimPlan::Refuse;
    }
    match live {
        LiveTitleClaim::Same => return TitleClaimPlan::Replay,
        LiveTitleClaim::Other => return TitleClaimPlan::Refuse,
        LiveTitleClaim::None => {}
    }
    if matches!(work.effect, TitleEffectHold::Accepted) {
        return TitleClaimPlan::Generate {
            attempts: work.attempts,
        };
    }
    let unknown = title_effect_unknown(work.effect);
    if (unknown && !matches!(work.title, HeldTitle::Missing)) || work.settled || !work.due {
        return TitleClaimPlan::Refuse;
    }
    if unknown || work.attempts >= limit {
        return TitleClaimPlan::FallbackOnly;
    }
    TitleClaimPlan::Generate {
        attempts: work.attempts + 1,
    }
}

/// The facts of one request to store a title under a claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TitleCompletion {
    pub title: HeldTitle,
    pub effect: TitleEffectHold,
    /// This exact claim already stored a title.
    pub completed: bool,
    /// The Agent still holds this exact claim.
    pub held: bool,
    pub claim_expired: bool,
    pub claim_generates: bool,
    pub claim_terminal: bool,
    pub generated: bool,
    pub fallback: bool,
    /// The title equals the accepted result of the retained effect.
    pub same_title: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleCompletionPlan {
    Refuse,
    /// The same claim repeats a commit whose response was lost.
    Replay,
    Store {
        settled: bool,
    },
}

// Rule — Only the held claim stores a title that its effect permits. A repeated claim is confirmed without another write, and only a retained fallback stays open for a later attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures title_completion_plan_rule(request, plan),
))]
pub fn title_completion_plan(request: TitleCompletion) -> TitleCompletionPlan {
    if request.completed {
        return TitleCompletionPlan::Replay;
    }
    if matches!(request.title, HeldTitle::Final)
        || !request.held
        || !title_effect_permits(
            request.effect,
            request.generated,
            request.fallback,
            request.same_title,
        )
        || (title_effect_unknown(request.effect) && request.claim_generates)
        || (!matches!(request.effect, TitleEffectHold::Untracked) && request.claim_expired)
        || (!request.claim_generates && !request.fallback)
    {
        return TitleCompletionPlan::Refuse;
    }
    TitleCompletionPlan::Store {
        settled: request.claim_terminal || !request.fallback,
    }
}

// Rule — A retained effect may run only under the unexpired claim that it names, while no final title exists.
#[cfg_attr(verus_keep_ghost, verus_spec(live =>
    ensures title_effect_live_rule(claimed, held, expired, title, live),
))]
pub fn title_effect_live(claimed: bool, held: bool, expired: bool, title: HeldTitle) -> bool {
    claimed && held && !expired && !matches!(title, HeldTitle::Final)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleEffectWrite {
    Refuse,
    /// The retained result already is the offered title.
    Replay,
    /// Retain the intent, with the offered title if there is one.
    Retain,
}

// Rule — An effect is retained once for its original intent. Its first accepted title is final, and a repeat of that title is confirmed without another write.
#[cfg_attr(verus_keep_ghost, verus_spec(write =>
    ensures title_effect_write_rule(effect, same_intent, offered, same_title, live, write),
))]
pub fn title_effect_write(
    effect: TitleEffectHold,
    same_intent: bool,
    offered: bool,
    same_title: bool,
    live: bool,
) -> TitleEffectWrite {
    match effect {
        TitleEffectHold::Accepted if same_intent && offered && same_title => {
            TitleEffectWrite::Replay
        }
        TitleEffectHold::Unresolved if same_intent && live => TitleEffectWrite::Retain,
        TitleEffectHold::Ready if !offered && live => TitleEffectWrite::Retain,
        _ => TitleEffectWrite::Refuse,
    }
}

/// Which part of the log can hold the first turn that names the Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleSearch {
    WholeLog,
    /// Skip the setup turn and everything before the next turn.
    AfterTurn(u64),
    NotYet,
}

// Rule — A setup message never names the Agent, so the search starts after its turn. A task message or no first message leaves the whole log.
#[cfg_attr(verus_keep_ghost, verus_spec(search =>
    ensures title_search_rule(setup, setup_turn, search),
))]
pub fn title_search(setup: bool, setup_turn: Option<u64>) -> TitleSearch {
    match setup_turn {
        _ if !setup => TitleSearch::WholeLog,
        Some(turn) => TitleSearch::AfterTurn(turn),
        None => TitleSearch::NotYet,
    }
}

// Rule — A title page has between one row and the page limit, and a cursor is never empty.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures title_page_rule(limit, maximum, empty_cursor, valid),
))]
pub fn valid_title_page(limit: u16, maximum: u16, empty_cursor: bool) -> bool {
    limit > 0 && limit <= maximum && !empty_cursor
}
