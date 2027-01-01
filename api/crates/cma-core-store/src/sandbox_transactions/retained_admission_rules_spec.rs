verus! {

pub open spec fn retained_pause_reason_rule<C>(cause: &RetainedPauseCause<'_, C>, reason: PauseReason) -> bool {
    reason == match cause {
        RetainedPauseCause::Manual => PauseReason::Manual,
        RetainedPauseCause::PrepaidFunding => PauseReason::PrepaidFunding,
        RetainedPauseCause::Inactivity { .. } => PauseReason::Inactivity,
        RetainedPauseCause::SpendStop => PauseReason::SpendStop,
        RetainedPauseCause::CreditStop(_) => PauseReason::CreditStop,
    }
}

pub open spec fn quiet_pause_rule(reason: PauseReason, waits: bool) -> bool {
    waits <==> reason is Inactivity || reason is SpendStop
}

pub open spec fn quiet_pause_step_rule(reason: PauseReason, cohort: Option<bool>, step: QuietPause) -> bool {
    let waits = reason is Inactivity || reason is SpendStop;
    match step {
        QuietPause::Check => waits && cohort is None,
        QuietPause::Accept => !waits || cohort == Some(true),
        QuietPause::Refuse => waits && cohort == Some(false),
    }
}

pub open spec fn quiet_activity_rule<T, R>(activity: &AgentActivity<T, R>, quiet: bool) -> bool {
    quiet <==> activity.active_turn is None && activity.settled && activity.stop_reason is None && activity.queued == 0
}

pub open spec fn quiet_participant_rule<T, R>(status: AgentStatus, activity: &AgentActivity<T, R>, accepted: bool) -> bool {
    accepted <==> (status is Ready || status is Paused) && quiet_activity_rule(activity, true)
}

pub open spec fn quiet_member<T, R>(agent: (AgentStatus, AgentActivity<T, R>)) -> bool {
    quiet_participant_rule(agent.0, &agent.1, true)
}

pub open spec fn quiet_cohort_rule<T, R>(agents: Seq<(AgentStatus, AgentActivity<T, R>)>, accepted: bool) -> bool {
    accepted <==> forall |i: int| 0 <= i < agents.len() ==> quiet_member(#[trigger] agents[i])
}

pub open spec fn parking_step_rule<T, D>(status: AgentStatus, active_turn: Option<T>, turn_timeout: Option<D>, step: ParkingStep) -> bool {
    let kept = status is Starting || status is Paused;
    match step {
        ParkingStep::Park => !kept,
        ParkingStep::Refuse => kept && (active_turn is Some || turn_timeout is Some),
        ParkingStep::Keep => kept && active_turn is None && turn_timeout is None,
    }
}

pub open spec fn update_agent_parking_rule<T, R, D>(
    agent: (&str, &str), sandbox: (&str, &str), status: AgentStatus, activity: &AgentActivity<T, R>, turn_timeout: Option<D>, parks: bool,
) -> bool {
    parks <==> agent.0@ == sandbox.0@ && agent.1@ == sandbox.1@ && status is Ready
        && quiet_activity_rule(activity, true) && turn_timeout is None
}

pub open spec fn admitted_generation_rule(image: &str, stored: StoredGeneration, running: i64, agrees: bool) -> bool {
    agrees <==> image@.len() > 0 && match stored {
        StoredGeneration::Absent | StoredGeneration::Null => true,
        StoredGeneration::Integer(stored) => stored == running,
        StoredGeneration::Other => false,
    }
}

pub open spec fn update_parking_kind_rule(kind: MajorOpKind, parks: bool) -> bool {
    parks <==> kind is UpdateSandboxImage
}

pub open spec fn saved_generation_rule(stored: StoredGeneration, saved: SavedGeneration) -> bool {
    match saved {
        SavedGeneration::Used(used) => match stored {
            StoredGeneration::Absent | StoredGeneration::Null => used == 0,
            StoredGeneration::Integer(stored) => stored >= 0 && used == stored,
            StoredGeneration::Other => false,
        },
        SavedGeneration::Negative => stored matches StoredGeneration::Integer(stored) && stored < 0,
        SavedGeneration::Invalid => stored is Other,
    }
}

pub open spec fn followup_revive_rule(target: Option<&str>, image: &str, requested: bool, takes: bool) -> bool {
    takes <==> match target {
        Some(target) => target@ != image@ && requested,
        None => true,
    }
}

pub open spec fn pausable_generation_rule(provisioned: Option<u64>, generation: Option<u64>) -> bool {
    match generation {
        Some(generation) => provisioned == Some(generation) && generation > 0,
        None => provisioned is None || provisioned == Some(0u64),
    }
}

pub open spec fn following_generation_rule(used: u64, high_water: u64, next: Option<u64>) -> bool {
    let highest = if used > high_water { used as int } else { high_water as int };
    match next {
        Some(next) => next as int == highest + 1,
        None => highest == u64::MAX,
    }
}

pub open spec fn number_after_rule(last: u64, steps: u64, next: Option<u64>) -> bool {
    match next {
        Some(next) => next as int == last as int + steps as int,
        None => last as int + steps as int > u64::MAX,
    }
}

pub open spec fn interruption_position_rule(entries: Seq<ParkedEntry>, position: Option<usize>) -> bool {
    match position {
        Some(position) => position < entries.len() && entries[position as int] is TurnInterrupted
            && forall |i: int| 0 <= i < position ==> !((#[trigger] entries[i]) is TurnInterrupted),
        None => forall |i: int| 0 <= i < entries.len() ==> !((#[trigger] entries[i]) is TurnInterrupted),
    }
}

pub open spec fn stored_pause_cause_rule(reason: PauseReason, text: Seq<char>) -> bool {
    text == match reason {
        PauseReason::Manual => "manual"@,
        PauseReason::PrepaidFunding => "prepaid_funding"@,
        PauseReason::Inactivity => "inactivity"@,
        PauseReason::SpendStop => "spend_stop"@,
        PauseReason::CreditStop => "credit_stop"@,
    }
}

}
