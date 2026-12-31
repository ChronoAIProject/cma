verus! {
pub open spec fn measured_prepare_elapsed(now: u64, lookback: u64) -> int {
    if now < lookback { 0 } else { now as int - lookback as int }
}

pub open spec fn measured_prepare_boundary_rule(now: u64, lookback: u64, boundary: u64) -> bool {
    let elapsed = measured_prepare_elapsed(now, lookback);
    boundary as int % 60 == 0 && boundary as int <= elapsed < boundary as int + 60
}

pub open spec fn measured_prepare_minute_rule(
    now: u64, capture_start: u64, next_minute: u64, replay_minute: u64, replay_turn: bool,
    selected: Option<MeasuredPrepareMinute>,
) -> bool {
    let closed_before = measured_prepare_elapsed(now, 120) / 60 * 60;
    let age_floor = measured_prepare_elapsed(now, 2_592_000) / 60 * 60;
    let replay_floor = if age_floor >= capture_start { age_floor } else { capture_start as int };
    let replay_at = if replay_floor >= replay_minute { replay_floor } else { replay_minute as int };
    let replay_available = replay_at < next_minute && (replay_turn || next_minute >= closed_before);
    let wanted = if replay_available { replay_at } else { next_minute as int };
    match selected {
        None => wanted >= closed_before,
        Some(read) => read.minute as int == wanted && wanted < closed_before && read.replay == replay_available,
    }
}

}
