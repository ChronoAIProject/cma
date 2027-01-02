// The exact conditions under which a stopped Agent may restart, and what its Restart continues.

verus! {

pub open spec fn restart_plan_target_rule(expected: AgentStatus, status: AgentStatus, seen: u64, revision: u64, admitted: bool) -> bool {
    admitted <==> {
        &&& expected is Stopped
        &&& status is Stopped
        &&& revision == seen
    }
}

pub open spec fn restart_plan_acknowledgement_rule(kept: (&str, &str), conversation: &str, worktree: &str, named: bool) -> bool {
    named <==> kept.0@ == conversation@ && kept.1@ == worktree@
}

pub open spec fn restart_plan_parents_rule(parents: &RestartParents, ready: bool) -> bool {
    ready <==> {
        &&& parents.workspace is Ready
        &&& parents.sandbox is Active
        &&& parents.credential
        &&& !parents.operation
        &&& !parents.capture
    }
}

pub open spec fn restart_plan_ground_rule(stored: &RestartGround<'_>, named: &RestartGround<'_>, same: bool) -> bool {
    same <==> {
        &&& match (stored.runtime, named.runtime) {
            (Some(stored), Some(named)) => crate::agent_control_transaction::restart_pin::rules::restart_pin_runtime_rule(&stored, &named, true),
            (None, None) => true,
            _ => false,
        }
        &&& stored.conversation is Some && named.conversation is Some && stored.conversation->0@ == named.conversation->0@
        &&& stored.revisions == named.revisions
        &&& crate::agent_restart_predecessor::rules::evidence_rule(&stored.stop, &named.stop, true)
    }
}

pub open spec fn restart_plan_source_rule(parents: &RestartParents, stored: &RestartGround<'_>, named: &RestartGround<'_>, admitted: bool) -> bool {
    admitted <==> restart_plan_parents_rule(parents, true) && restart_plan_ground_rule(stored, named, true)
}

pub open spec fn restart_plan_output_rule(kept: &KeptOutput<'_>, conversation: Option<&str>, incarnation: Option<u64>, last: u64, retained: bool) -> bool {
    retained <==> {
        &&& incarnation == Some(kept.incarnation)
        &&& conversation matches Some(present) && present@ == kept.conversation@
        &&& kept.after <= last
    }
}

pub open spec fn restart_plan_message_rule(open: bool, turn: Option<u64>, active: bool, last: u64, message: FirstMessage) -> bool {
    let provable = turn is Some && !active && last > turn->0 + 1;
    match message {
        FirstMessage::Settled => !open,
        FirstMessage::Unsettled => open && !provable,
        FirstMessage::Interrupted { started, ended, stopped } => open && provable && started == turn->0 && ended == last - 1 && stopped == last,
    }
}

pub open spec fn restart_plan_interruption_rule(turn: u64, log: &InterruptedTurn<'_>, stopped_at: Option<&str>, proved: bool) -> bool {
    proved <==> {
        &&& log.started == Some(turn)
        &&& log.ended == Some(turn)
        &&& log.reason matches Some(reason) && reason@ == "owner"@
        &&& stopped_at matches Some(recorded) && recorded@ == log.stopped@
        &&& crate::agent_restart_predecessor::rules::times_rule(log.ended_at, log.stopped_at, true)
    }
}

pub open spec fn restart_plan_incarnation_rule(present: Option<u64>, next: Option<u64>) -> bool {
    match next {
        Some(next) => present is Some && next == present->0 + 1,
        None => present is None || present->0 == u64::MAX,
    }
}

pub open spec fn restart_plan_refusal_rule(interrupted: bool, active: bool, refusal: PlanRefusal) -> bool {
    refusal is TurnUnsettled <==> interrupted || active
}

pub open spec fn restart_plan_place_rule(last: u64, planned: u64, index: u64, place: Option<u64>) -> bool {
    match place {
        Some(place) => place == last + index + 1 && place <= planned,
        None => last + index + 1 > planned,
    }
}

}
