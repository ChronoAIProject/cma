verus! {

pub open spec fn evident_turn_rule(
    sequence: u64, named: u64, dispatched: u64, message: bool, same_origin: bool, own: Option<bool>,
) -> bool {
    let foreign = message && !same_origin && named == dispatched;
    match own {
        None => named != sequence || foreign,
        Some(own) => named == sequence && !foreign && (own <==> sequence == dispatched),
    }
}

pub open spec fn evident_fence_rule(
    same_time: bool, fences: bool, message: bool, turn: Option<u64>, dispatched: u64, valid: bool,
) -> bool {
    valid <==> fences && same_time && (!message ==> turn == Some(dispatched))
}

pub open spec fn delivery_step_rule(from: DeliveryStage, to: DeliveryStage, allowed: bool) -> bool {
    let settled = from is Observed || from is NotWritten || from is RuntimeLost;
    !allowed <==> from != to && (settled || to is Fenced || (from is Written && !(to is Observed)))
}

pub open spec fn delivery_effect_rule(
    stage: DeliveryStage, message: bool, open_first: bool, approvals: bool, effect: DeliveryEffect,
) -> bool {
    let arrived = stage is Written || stage is Observed;
    let resumes = arrived && message && open_first && !approvals;
    let waits = stage is Uncertain && open_first;
    match effect {
        DeliveryEffect::Completes => arrived && !message,
        DeliveryEffect::Fails => stage is NotWritten || stage is RuntimeLost,
        DeliveryEffect::WaitsForAction => waits,
        DeliveryEffect::Resumes => resumes,
        DeliveryEffect::Nothing => stage is Fenced || (stage is Uncertain && !waits) || (arrived && message && !resumes),
    }
}

pub open spec fn outcome_step_rule(
    held: EvidentOutcome, held_lost: bool, next: EvidentOutcome, next_lost: bool, step: OutcomeStep,
) -> bool {
    let keeps = held is Failed && held_lost && next is Cancelled;
    let replaces = held is Cancelled && next is Failed && next_lost;
    match step {
        OutcomeStep::Keep => keeps,
        OutcomeStep::Take => held is Open || held == next || replaces,
        OutcomeStep::Refuse => !(held is Open) && held != next && !keeps && !replaces,
    }
}

pub open spec fn missed_turn_rule(
    interrupt: bool, ended: u64, dispatched: u64, running: Option<u64>, stage: DeliveryStage, missed: bool,
) -> bool {
    let settled = stage is Observed || stage is NotWritten || stage is RuntimeLost;
    missed <==> interrupt && !settled && running == Some(dispatched) && ended == dispatched
}

pub open spec fn deferred_source_rule(
    deferral: bool, stage: DeliveryStage, marker: Option<(u64, bool)>, sequence: u64, same_detail: bool, deferred: bool,
) -> bool {
    deferred <==> marker is Some && marker->Some_0.0 + 1 == sequence && marker->Some_0.1 && stage is NotWritten
        && deferral && same_detail
}

pub open spec fn proved_miss_rule(
    turn_completed: bool, stage: DeliveryStage, active: Option<u64>, dispatched: u64, receipt_completed: bool, proved: bool,
) -> bool {
    proved <==> stage is Written && turn_completed && receipt_completed && active != Some(dispatched)
}

pub open spec fn expired_interrupt_rule(state: EndedInterrupt, now: u64, expires: u64, ended: bool) -> bool {
    let current = state.same_operation && state.same_delivery && state.own_lease;
    ended <==> expires <= now && current && state.command_open && state.agent_idle && state.outcome_open
}

pub open spec fn dispatch_runtime_rule(live: bool, generation: Option<u64>, dispatched: u64, lost: bool) -> bool {
    !lost <==> live && generation == Some(dispatched)
}

pub open spec fn released_lease_rule(ended: bool, stage: DeliveryStage, releases: bool) -> bool {
    !releases <==> !ended && !(stage is Written) && !(stage is Observed)
}

}
