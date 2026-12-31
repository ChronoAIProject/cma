verus! {

pub open spec fn title_effect_unknown_rule(effect: TitleEffectHold, unknown: bool) -> bool {
    unknown <==> effect is Unknown || effect is Unresolved
}

pub open spec fn title_effect_permits_rule(
    effect: TitleEffectHold, generated: bool, fallback: bool, same_title: bool, permitted: bool,
) -> bool {
    &&& effect is Untracked ==> permitted
    &&& effect is Accepted ==> permitted == (generated && same_title)
    &&& !(effect is Untracked) && !(effect is Accepted) ==> permitted == fallback
}

pub open spec fn unknown_title_effect(effect: TitleEffectHold) -> bool {
    title_effect_unknown_rule(effect, true)
}

pub open spec fn title_candidate_rule(work: TitleWork, candidate: bool) -> bool {
    candidate <==> {
        &&& work.transcript && work.due && !work.settled
        &&& work.title is Missing || (work.title is Fallback && !unknown_title_effect(work.effect))
    }
}

pub open spec fn title_claim_open(work: TitleWork, live: LiveTitleClaim) -> bool {
    &&& work.transcript && !(work.title is Final) && live is None
    &&& work.effect is Accepted || (work.due && !work.settled
        && (unknown_title_effect(work.effect) ==> work.title is Missing))
}

pub open spec fn title_claim_plan_rule(
    work: TitleWork, live: LiveTitleClaim, limit: u32, plan: TitleClaimPlan,
) -> bool {
    match plan {
        TitleClaimPlan::Replay => live is Same && work.transcript && !(work.title is Final),
        TitleClaimPlan::Generate { attempts } => title_claim_open(work, live)
            && if work.effect is Accepted {
                attempts == work.attempts
            } else {
                !unknown_title_effect(work.effect) && attempts <= limit && attempts == work.attempts + 1
            },
        TitleClaimPlan::FallbackOnly => title_claim_open(work, live) && !(work.effect is Accepted)
            && (unknown_title_effect(work.effect) || work.attempts >= limit),
        TitleClaimPlan::Refuse => !title_claim_open(work, live)
            && !(live is Same && work.transcript && !(work.title is Final)),
    }
}

pub open spec fn title_storable(request: TitleCompletion) -> bool {
    &&& request.held && !(request.title is Final)
    &&& title_effect_permits_rule(request.effect, request.generated, request.fallback, request.same_title, true)
    &&& unknown_title_effect(request.effect) ==> !request.claim_generates
    &&& request.claim_expired ==> request.effect is Untracked
    &&& request.claim_generates || request.fallback
}

pub open spec fn title_completion_plan_rule(request: TitleCompletion, plan: TitleCompletionPlan) -> bool {
    match plan {
        TitleCompletionPlan::Replay => request.completed,
        TitleCompletionPlan::Store { settled } => !request.completed && title_storable(request)
            && settled == (request.claim_terminal || !request.fallback),
        TitleCompletionPlan::Refuse => !request.completed && !title_storable(request),
    }
}

pub open spec fn title_effect_live_rule(claimed: bool, held: bool, expired: bool, title: HeldTitle, live: bool) -> bool {
    live <==> claimed && held && !expired && (title is Missing || title is Fallback)
}

pub open spec fn title_effect_write_rule(
    effect: TitleEffectHold, same_intent: bool, offered: bool, same_title: bool, live: bool, write: TitleEffectWrite,
) -> bool {
    let replays = effect is Accepted && same_intent && offered && same_title;
    let retains = live && if offered {
        effect is Unresolved && same_intent
    } else {
        effect is Ready || (effect is Unresolved && same_intent)
    };
    &&& write is Replay <==> replays
    &&& write is Retain <==> retains
}

pub open spec fn title_search_rule(setup: bool, setup_turn: Option<u64>, search: TitleSearch) -> bool {
    match search {
        TitleSearch::WholeLog => !setup,
        TitleSearch::AfterTurn(turn) => setup && setup_turn == Some(turn),
        TitleSearch::NotYet => setup && setup_turn is None,
    }
}

pub open spec fn title_page_rule(limit: u16, maximum: u16, empty_cursor: bool, valid: bool) -> bool {
    valid <==> 1 <= limit <= maximum && !empty_cursor
}

}
