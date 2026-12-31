verus! {

pub open spec fn ended_step_rule(held: Option<&HeldStep>, ended: &EndedStep, ends: bool) -> bool {
    ends <==> (held matches Some(held) && {
        &&& held.kind == ended.kind && held.phase is Executing
        &&& held.fence == ended.latest && held.fence == ended.fence
        &&& held.owner@ == ended.holder@
    })
}

pub open spec fn published_stop_rule(current: AgentStatus, next: AgentStatus, numbered: bool, stops: bool) -> bool {
    stops <==> current is Stopping && next is Stopped && numbered
}

pub open spec fn bound_base_rule(current: AgentStatus, starts: bool, base: &BaseWrite, binds: bool) -> bool {
    binds <==> {
        &&& current is Starting && starts && base.stored_base@ == ""@
        &&& (base.next matches Some((expected, next)) && expected == base.stored_revision && next@ != ""@)
    }
}

pub open spec fn waited_step(step: &WaitedStep) -> bool {
    &&& step.current is Starting && step.next is Starting && step.starts && step.untouched
    &&& step.logs == 0 && !step.writes_worktree && !step.writes_event
}

#[verifier::prophetic]
pub open spec fn repeated_wait_rule<T, F: FnOnce(&T, &T) -> bool>(
    step: &WaitedStep, ready: &T, appended: &T, not_before: F, waits: bool,
) -> bool {
    if waits {
        waited_step(step) && not_before.ensures((ready, appended), true)
    } else {
        !waited_step(step) || not_before.ensures((ready, appended), false)
    }
}

pub open spec fn publication_live_lease_rule(starts: bool, stops: bool, untouched: bool, same_receipts: bool, needed: bool) -> bool {
    needed <==> if untouched { starts } else { stops && same_receipts }
}

}
