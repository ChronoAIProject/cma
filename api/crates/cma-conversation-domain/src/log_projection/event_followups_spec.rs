verus! {

pub open spec fn usage_target_rule(
    active: Option<u64>, completed: Option<u64>, named: Option<u64>,
    turn_input: u64, turn_output: u64, target: UsageTarget,
) -> bool {
    let wants_turn = named is Some;
    let active_match = wants_turn && named == active;
    let completed_match = wants_turn && named == completed;
    match target {
        UsageTarget::Active => active_match,
        UsageTarget::Completed => completed_match && !active_match,
        UsageTarget::TurnMissing => wants_turn && !active_match && !completed_match,
        UsageTarget::TotalOnly => !wants_turn && turn_input + turn_output == 0,
        UsageTarget::TurnTokensWithoutTurn => !wants_turn && turn_input + turn_output > 0,
    }
}

pub open spec fn issued_steering_rule(
    operation: u64, row: u64, active: Option<(u64, Option<u64>)>, valid: bool,
) -> bool {
    valid == (operation == row && active is Some && active->Some_0.1 is Some)
}

pub open spec fn turn_metadata_target_rule(
    active: Option<(u64, Option<u64>)>, named: u64, valid: bool,
) -> bool {
    valid == (active is Some && active->Some_0.0 == named && active->Some_0.1 is None)
}

pub open spec fn queued_origin_effects_rule(
    origin: Option<u64>, turn: u64, effects: Option<[QueuedOriginEffect; 2]>,
) -> bool {
    match effects {
        None => origin is None,
        Some(effects) => {
            let retirement = effects@[0];
            let owner = effects@[1];
            &&& origin is Some
            &&& retirement == (QueuedOriginEffect::ConsumeReference { sequence: origin->Some_0, turn })
            &&& owner == (QueuedOriginEffect::RecordOwnerMessage { sequence: origin->Some_0, turn })
        },
    }
}

pub open spec fn gap_projection_rule(
    native_generation: Option<u64>, active: Option<(Option<u64>, u64)>, row: u64,
    frames: u64, plan: GapProjection,
) -> bool {
    let permitted = native_generation is Some && frames > 0;
    let retained_first = match active->Some_0.0 {
        Some(first) => first,
        None => row,
    };
    match plan {
        GapProjection::InvalidSource => !permitted,
        GapProjection::Idle => permitted && active is None,
        GapProjection::Add { first, lost } => {
            &&& permitted && active is Some
            &&& first == retained_first
            &&& lost as int == active->Some_0.1 as int + frames
        },
        GapProjection::Overflow { first } => {
            &&& permitted && active is Some
            &&& first == retained_first
            &&& active->Some_0.1 as int + frames > u64::MAX
        },
    }
}

pub open spec fn metadata_pair_rule(key: &str, value: &str, valid: bool) -> bool {
    valid == (key@.len() <= 64 && value@.len() <= 512)
}

pub open spec fn metadata_count_rule(entries: usize, valid: bool) -> bool {
    valid == (0 < entries < 17)
}

}
