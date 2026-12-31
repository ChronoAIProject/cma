verus! {

pub open spec fn output_text(value: Option<&str>) -> Option<Seq<char>> {
    match value { Some(text) => Some(text@), None => None }
}

pub open spec fn output_proof_current_rule(
    stored: ProofIdentity, created_at: &str, generation: Option<u64>, revision: u64, result: bool,
) -> bool {
    result <==> {
        &&& output_text(stored.created_at) == Some(created_at@)
        &&& generation is Some && stored.generation == generation
        &&& stored.through == Some(revision)
    }
}

pub open spec fn output_names_turn(active_turn: Option<u64>, turn: u64, stored: StoredRange) -> bool {
    active_turn == Some(turn) && stored.turn == active_turn
}

pub open spec fn output_text_floor_rule(
    active_turn: Option<u64>, turn: u64, stored: StoredRange, revision: u64, result: Option<u64>,
) -> bool {
    let bridged = output_names_turn(active_turn, turn, stored) && (stored.from matches Some(first) && 0 < first < revision);
    result == if bridged { stored.from } else { None }
}

pub open spec fn output_progress_floor_rule(
    active_turn: Option<u64>, turn: u64, stored: StoredRange, revision: u64, stored_fence: Option<u64>,
    fence: Option<u64>, result: Option<u64>,
) -> bool {
    let bridged = {
        &&& output_names_turn(active_turn, turn, stored) && fence is Some && stored_fence == fence
        &&& stored.from matches Some(first) && 0 < first <= revision
    };
    result == if bridged { stored.from } else { None }
}

pub open spec fn output_batch_rule(
    entries: usize, revision: u64, next_revision: u64, last_seq: u64, next_last_seq: u64, result: bool,
) -> bool {
    result <==> {
        &&& next_revision as int - revision as int == 1
        &&& next_last_seq as int - last_seq as int == entries as int && entries != 0
    }
}

pub open spec fn output_execution_rule(
    operation: RetainedOperation, reported: u64, active_turn: Option<u64>, generation: Option<u64>, result: bool,
) -> bool {
    result <==> {
        &&& operation.message && !(operation.stage is Other) && reported == operation.sequence
        &&& active_turn matches Some(turn) && turn == operation.turn
        &&& generation matches Some(bound) && bound == operation.generation
    }
}

pub open spec fn output_turn_falls(old: Option<TurnTokens>, new: TurnTokens) -> bool {
    old matches Some(earlier) && earlier.sequence == new.sequence
        && (new.input < earlier.input || new.output < earlier.output)
}

pub open spec fn output_usage_rule(
    usage: UsageCounters, usage_conversation: &str, previous: Option<(UsageCounters, bool)>,
    active_turn: Option<u64>, conversation: Option<&str>, result: bool,
) -> bool {
    result <==> {
        &&& usage.turn matches Some(turn) && active_turn == Some(turn.sequence)
        &&& output_text(conversation) == Some(usage_conversation@)
        &&& previous matches Some((old, unchanged)) ==> {
            &&& !unchanged && usage.input >= old.input && usage.output >= old.output
            &&& !output_turn_falls(old.turn, usage.turn->0)
        }
    }
}

pub open spec fn output_prior_mode_rule(
    stored: Option<&str>, generation: Option<u64>, next_generation: Option<u64>, same_conversation: bool,
    same_settings: bool, result: Option<&str>,
) -> bool {
    let kept = generation is Some && next_generation == generation && same_conversation && same_settings;
    output_text(result) == if kept { output_text(stored) } else { None }
}

pub open spec fn output_flushed_message_rule(events: Seq<PresentedEvent>, result: bool) -> bool {
    result <==> {
        &&& events.len() > 1 && events[0] is Message
        &&& forall |i: int| 1 <= i < events.len() ==> !(#[trigger] events[i] is Text)
    }
}

pub open spec fn output_run_start(events: Seq<PresentedEvent>) -> int {
    if output_flushed_message_rule(events, true) { 1 } else { 0 }
}

pub open spec fn output_run_view(run: PresentedRun) -> (bool, Option<Seq<char>>) {
    (run.extends, output_text(run.mode))
}

// One event: whether the range continues, and which mode is known afterwards.
pub open spec fn output_run_step(
    before: (bool, Option<Seq<char>>), event: PresentedEvent, alone: bool,
) -> (bool, Option<Seq<char>>) {
    match event {
        PresentedEvent::Tool => before,
        PresentedEvent::Text { empty } => if empty { (false, None) } else { before },
        PresentedEvent::Usage => (before.0 && alone, before.1),
        PresentedEvent::Mode(reported) => (before.0 && before.1 == Some(reported@), Some(reported@)),
        PresentedEvent::Message => (false, before.1),
        PresentedEvent::Boundary => (false, before.1),
        PresentedEvent::Other => (false, None),
    }
}

pub open spec fn output_run_after(
    prior: Option<&str>, same_state: bool, events: Seq<PresentedEvent>, end: int,
) -> (bool, Option<Seq<char>>)
    decreases end
{
    if end <= output_run_start(events) || end <= 0 {
        (same_state, output_text(prior))
    } else {
        output_run_step(output_run_after(prior, same_state, events, end - 1), events[end - 1], events.len() == 1)
    }
}

pub open spec fn output_presented_run_rule(
    prior: Option<&str>, same_state: bool, events: Seq<PresentedEvent>, result: PresentedRun,
) -> bool {
    output_run_view(result) == output_run_after(prior, same_state, events, events.len() as int)
}

pub open spec fn output_presented_anchor_rule(
    run: PresentedRun, turn: Option<u64>, floor: Option<u64>, revision: u64, generation: Option<u64>,
    fence: Option<u64>, result: Option<PresentedAnchor>,
) -> bool {
    let stored = generation is Some && fence is Some && (turn is Some || run.mode is Some);
    let continued = run.extends && turn is Some && floor is Some;
    match result {
        Some(anchor) => {
            &&& stored && Some(anchor.generation) == generation && Some(anchor.fence) == fence
            &&& anchor.from == if continued { floor->0 } else { revision }
        },
        None => !stored,
    }
}

pub open spec fn output_text_only_rule(same_state: bool, events: Seq<PresentedEvent>, result: bool) -> bool {
    result <==> same_state && forall |i: int| 0 <= i < events.len() ==>
        #[trigger] events[i] == (PresentedEvent::Text { empty: false })
}

pub open spec fn output_stored_number_rule(value: u64, result: Option<i64>) -> bool {
    match result {
        Some(stored) => stored as int == value as int,
        None => value as int > i64::MAX as int,
    }
}

pub open spec fn output_fits(value: u64) -> bool { value as int <= i64::MAX as int }

pub open spec fn output_text_range_rule(
    floor: Option<u64>, revision: u64, next_revision: u64, turn: Option<u64>, generation: Option<u64>,
    result: Option<TextRange>,
) -> bool {
    let first = match floor { Some(first) => first, None => revision };
    let stored = {
        &&& turn matches Some(turn) && output_fits(turn)
        &&& generation matches Some(generation) && output_fits(generation)
        &&& output_fits(first) && output_fits(next_revision)
    };
    match result {
        Some(range) => stored && range.from as int == first as int && range.through as int == next_revision as int
            && range.turn as int == turn->0 as int && range.generation as int == generation->0 as int,
        None => !stored,
    }
}

pub open spec fn output_withdrawal_rule(state: WithdrawalState, result: Withdrawal) -> bool {
    let restarts = state.turn is Some && !state.replay;
    let storable = {
        &&& state.revision as int + 1 <= i64::MAX as int && output_fits(state.turn->0)
        &&& state.fence matches Some(fence) && fence as int + 1 <= i64::MAX as int
        &&& state.generation matches Some(generation) && output_fits(generation)
    };
    match result {
        Withdrawal::Fence => state.turn is None || (state.replay && !state.presented),
        Withdrawal::FenceAndPresentation => state.turn is Some && state.replay && state.presented,
        Withdrawal::Restart(anchor) => restarts && storable
            && anchor.revision as int == state.revision as int + 1 && anchor.fence as int == state.fence->0 as int + 1
            && anchor.turn as int == state.turn->0 as int && anchor.generation as int == state.generation->0 as int,
        Withdrawal::Refused => restarts && !storable,
    }
}

// The progress since the request is proved when one of the two ranges starts at or before its revision.
pub open spec fn output_proved_since(current: CurrentProgress, revision: u64) -> bool {
    (current.text_floor matches Some(first) && first <= revision)
        || (current.progress_floor matches Some(first) && first <= revision)
}

pub open spec fn output_interrupt_rule(
    request: ClaimedInterrupt, current: CurrentProgress, result: Option<InterruptPosition>,
) -> bool {
    let prepared = {
        &&& request.claimed && request.guarded && request.interrupts
        &&& request.reported == Some(request.sequence) && request.sequence == request.last_seq
        &&& request.last_seq as int == request.expected_last_seq as int + 1
        &&& request.revision as int == request.expected_revision as int + 1
    };
    let follows = {
        &&& current.working && output_proved_since(current, request.expected_revision)
        &&& request.expected_revision < current.revision < u64::MAX
        &&& request.expected_last_seq < current.last_seq < u64::MAX
    };
    match result {
        Some(position) => prepared && follows && position.sequence as int == current.last_seq as int + 1
            && position.revision as int == current.revision as int + 1,
        None => !(prepared && follows),
    }
}

pub open spec fn output_interrupt_usage_rule(
    progressed: bool, progress_floor: Option<u64>, expected_revision: u64, result: bool,
) -> bool {
    result <==> progressed && progress_floor is Some && progress_floor->0 <= expected_revision
}

}
