verus! {

pub open spec fn measured_window_rule(now: u64, result: (u64, u64)) -> bool {
    let cutoff = if now < 120 { 0int } else { now as int - 120 };
    let oldest = if now < 2_592_000 { 0int } else { now as int - 2_592_000 };
    &&& result.0 as int == cutoff / 60 * 60
    &&& result.1 as int == oldest / 60 * 60
}

pub open spec fn measured_selection_rule(
    next: u64,
    replay: u64,
    replay_turn: bool,
    capture_start: u64,
    cutoff: u64,
    retention_floor: u64,
    result: Option<MeasuredMinuteSelection>,
) -> bool {
    let oldest = if retention_floor >= capture_start { retention_floor } else { capture_start };
    let candidate = if oldest >= replay { oldest } else { replay };
    let prefer_replay = (replay_turn || next >= cutoff) && candidate < next;
    &&& ((result matches Some(work) && work.replay)
        <==> prefer_replay && candidate < cutoff)
    &&& ((result matches Some(work) && !work.replay)
        <==> !prefer_replay && next < cutoff)
    &&& (result matches Some(work) ==> work.minute == if work.replay { candidate } else { next })
}

}
