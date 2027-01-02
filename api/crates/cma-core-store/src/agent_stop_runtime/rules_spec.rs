// The exact conditions under which a settled owner Stop stays closed on the runtime after a Pause and a Revive.

verus! {

pub open spec fn stop_text_is(stored: Option<&str>, text: &str) -> bool {
    stored matches Some(found) && found@ == text@
}

pub open spec fn closed_by_owner(agent: &ClosedAgent<'_>) -> bool {
    &&& agent.status is Stopped
    &&& stop_text_is(agent.reason, "owner")
    &&& agent.settled
}

pub open spec fn same_start(left: &EffectRuntime<'_>, right: &EffectRuntime<'_>) -> bool {
    &&& left.sandbox@ == right.sandbox@
    &&& left.generation == right.generation
    &&& left.home@ == right.home@
    &&& left.boot@ == right.boot@
}

pub open spec fn later_start(runtime: &EffectRuntime<'_>, previous: &EffectRuntime<'_>) -> bool {
    &&& runtime.sandbox@ == previous.sandbox@
    &&& runtime.home@.len() > 0 && runtime.home@ == previous.home@
    &&& runtime.generation > previous.generation
    &&& runtime.boot@.len() > 0 && runtime.boot@ != previous.boot@
}

pub open spec fn origin<'a>(stop: &StopEvidence<'a>) -> EffectRuntime<'a> {
    EffectRuntime { sandbox: stop.sandbox, generation: stop.generation, home: stop.home, boot: stop.boot }
}

pub open spec fn bound_to(binding: &BoundRuntime<'_>, stop: &StopEvidence<'_>) -> bool {
    binding.generation == Some(stop.generation) && stop_text_is(binding.boot, stop.boot)
}

pub open spec fn same_stop(left: &StopEvidence<'_>, right: &StopEvidence<'_>) -> bool {
    crate::agent_restart_predecessor::rules::evidence_rule(left, right, true)
}

pub open spec fn both_digests(dispatch: &[u8], receipt: &[u8]) -> bool {
    crate::agent_receiver_pause::rules::full(dispatch@) && crate::agent_receiver_pause::rules::full(receipt@)
}

pub open spec fn stop_runtime_owner_rule(agent: &ClosedAgent<'_>, stopped: bool) -> bool {
    stopped <==> closed_by_owner(agent)
}

pub open spec fn stop_runtime_later_rule(runtime: &EffectRuntime<'_>, previous: &EffectRuntime<'_>, later: bool) -> bool {
    later <==> later_start(runtime, previous)
}

pub open spec fn stop_runtime_origin_rule(stop: &StopEvidence<'_>, runtime: EffectRuntime<'_>) -> bool {
    runtime == origin(stop)
}

pub open spec fn stop_runtime_binding_rule(binding: &BoundRuntime<'_>, stop: &StopEvidence<'_>, same: bool) -> bool {
    same <==> bound_to(binding, stop)
}

pub open spec fn stop_runtime_closure_rule(agent: &ClosedAgent<'_>, stop: &StopEvidence<'_>, closure: &StoredClosure<'_>, precedes: bool, holds: bool) -> bool {
    holds <==> {
        &&& same_stop(&closure.stop, stop)
        &&& closure.revision == agent.revision
        &&& closure.worktree@ == agent.worktree@
        &&& stop_text_is(agent.conversation, closure.conversation)
        &&& closure.incarnation > 0 && agent.incarnation == Some(closure.incarnation)
        &&& later_start(&closure.runtime, &closure.pause)
        &&& later_start(&closure.runtime, &origin(stop))
        &&& closure.pause.home@ == stop.home@
        &&& closure.pause.generation >= stop.generation
        &&& bound_to(&closure.binding, stop)
        &&& precedes
        &&& both_digests(closure.dispatch, closure.receipt)
    }
}

pub open spec fn stop_runtime_running_rule<T>(closure: Option<T>, running: bool, qualified: Option<T>) -> bool {
    qualified == if running { closure } else { None }
}

pub open spec fn stop_runtime_relay_rule(conversation: &str, stop: &StopEvidence<'_>, qualified: Option<EffectRuntime<'_>>, closure: &StoredClosure<'_>, named: bool) -> bool {
    named <==> {
        &&& qualified matches Some(runtime) && same_start(&runtime, &closure.runtime)
        &&& same_stop(stop, &closure.stop)
        &&& conversation@ == closure.conversation@
        &&& bound_to(&closure.binding, stop)
    }
}

pub open spec fn stop_runtime_pause_rule(status: SandboxStatus, lease: Option<(MajorOpKind, OpExecPhase)>, predecessor: Option<MajorOpKind>, kept: bool, source: PauseSource) -> bool {
    let rolled_back = status is Paused && lease == Some((MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback));
    match source {
        PauseSource::Committed => !rolled_back,
        PauseSource::Kept => rolled_back && kept,
        PauseSource::Lost => rolled_back && !kept && predecessor == Some(MajorOpKind::PauseSandbox),
        PauseSource::Absent => rolled_back && !kept && predecessor != Some(MajorOpKind::PauseSandbox),
    }
}

pub open spec fn stop_runtime_repair_rule(agent: &ClosedAgent<'_>, finality: bool, acknowledged: bool, running: bool, needed: bool) -> bool {
    needed <==> finality && !acknowledged && closed_by_owner(agent) && !running
}

pub open spec fn stop_runtime_repeat_rule(stored: Option<u64>, revision: u64, current: bool) -> bool {
    current <==> (stored matches Some(stored) && stored >= revision)
}

pub open spec fn earlier_closure(agent: &ClosedAgent<'_>, stop: &StopEvidence<'_>, pause: &EffectRuntime<'_>, replaced: &BoundRuntime<'_>, pause_fence: u64, old: &StoredClosure<'_>) -> bool {
    &&& same_start(&old.runtime, &origin(stop))
    &&& old.stop.agent@ == agent.agent@
    &&& old.stop.workspace@ == agent.workspace@
    &&& old.worktree@ == agent.worktree@
    &&& stop_text_is(agent.conversation, old.conversation)
    &&& old.revive_fence < pause_fence
    &&& old.binding.runtime@ == replaced.runtime@
    &&& old.binding.version@ == replaced.version@
    &&& later_start(pause, &origin(stop))
}

pub open spec fn stop_runtime_source_rule(agent: &ClosedAgent<'_>, stop: &StopEvidence<'_>, pause: &EffectRuntime<'_>, replaced: &BoundRuntime<'_>, pause_fence: u64, earlier: Option<&StoredClosure<'_>>, source: Option<BindingSource>) -> bool {
    source == if same_start(pause, &origin(stop)) {
        Some(BindingSource::Replaced)
    } else if earlier is Some && earlier_closure(agent, stop, pause, replaced, pause_fence, earlier->0) {
        Some(BindingSource::Earlier)
    } else {
        None
    }
}

pub open spec fn stop_runtime_count_rule(replaced: Option<u64>, stopped: u64, page: u16, count: Option<u32>) -> bool {
    let revives = replaced->0 - stopped + 2;
    let readable = replaced is Some && replaced->0 >= stopped && revives <= page;
    match count {
        Some(count) => readable && count == revives,
        None => !readable,
    }
}

pub open spec fn stop_runtime_page_rule(found: usize, count: u32, complete: bool) -> bool {
    complete <==> found == count
}

pub open spec fn stop_runtime_event_rule(index: usize, revived: bool, at: &str, present: &str, replaced: &str, expected: bool) -> bool {
    expected <==> {
        &&& revived
        &&& index == 0 ==> at@ == present@
        &&& index == 1 ==> at@ == replaced@
    }
}

pub open spec fn stop_runtime_position_rule(place: (usize, usize), revived: bool, at: &str, present: &str, replaced: &str, step: ReviveStep) -> bool {
    if stop_runtime_event_rule(place.0, revived, at, present, replaced, false) {
        step is Refuse
    } else if place.0 + 1 == place.1 {
        step is UseThisTime
    } else {
        step is Continue
    }
}

pub open spec fn stop_runtime_carry_rule(runtime: &EffectRuntime<'_>, pause: &EffectRuntime<'_>, before: (bool, bool), running: bool, dispatch: &[u8], receipt: &[u8], admitted: bool) -> bool {
    admitted <==> {
        &&& before.0 && before.1
        &&& running
        &&& later_start(runtime, pause)
        &&& both_digests(dispatch, receipt)
    }
}

pub open spec fn stop_runtime_slot_rule(agent: &ClosedAgent<'_>, reopened: bool, kept: bool) -> bool {
    kept <==> closed_by_owner(agent) && !reopened
}

pub open spec fn stop_runtime_incarnation_rule(agent: &ClosedAgent<'_>, stop: &StopEvidence<'_>, earlier: Option<EffectRuntime<'_>>, pause: &EffectRuntime<'_>, incarnation: Option<u64>) -> bool {
    let closed_on = if earlier is Some { earlier->0 } else { origin(stop) };
    incarnation == if same_start(&closed_on, pause) && agent.incarnation != Some(0u64) { agent.incarnation } else { None }
}

pub open spec fn stop_runtime_first_rule<T>(earlier: Option<T>, paused: T, binding: T) -> bool {
    binding == if earlier is Some { earlier->0 } else { paused }
}

/// Whether the search reads an event of this kind.
pub open spec fn start_selected(search: StartSearch, kind: Seq<char>) -> bool {
    ||| kind == search.kinds@[0]@ || kind == search.kinds@[1]@ || kind == search.kinds@[2]@
    ||| kind == search.kinds@[3]@ || kind == search.kinds@[4]@ || kind == search.kinds@[5]@
}

/// An event after which another runtime of the Sandbox may run.
pub open spec fn changes_the_runtime(kind: Seq<char>) -> bool {
    ||| kind == "revived"@ || kind == "rotated"@ || kind == "home_restored"@ || kind == "failed"@
    ||| kind == "runtime_recovery_admitted"@ || kind == "runtime_recovery_quiesced"@
}

pub open spec fn stop_runtime_search_rule(count: u32, search: StartSearch) -> bool {
    &&& search.order == -1 && search.limit == count
    &&& forall |kind: Seq<char>| #[trigger] start_selected(search, kind) <==> changes_the_runtime(kind)
}

pub open spec fn stopped_carry_parent_rule(agent_sandbox: &str, agent_owner: &str, sandbox: &str, owner: &str, same: bool) -> bool {
    same <==> (agent_sandbox@, agent_owner@) == (sandbox@, owner@)
}

}
