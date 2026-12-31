verus! {
pub open spec fn reopen_generation_rule(previous: Option<u64>, paused: bool, active_turn: bool, turn_timeout: bool, boot_generation: u64, result: Option<u64>) -> bool {
    let qualified = paused && !active_turn && !turn_timeout && previous.is_some() && 0 < previous.unwrap() < u64::MAX;
    if !qualified { result.is_none() } else {
        result.is_some() && result.unwrap() as int >= previous.unwrap() as int + 1 && result.unwrap() >= boot_generation
            && (result.unwrap() as int == previous.unwrap() as int + 1 || result.unwrap() == boot_generation)
    }
}
pub open spec fn reopen_sequence_rule(previous: u64, logs: u64, result: Option<u64>) -> bool {
    let next = previous as int + logs as int;
    if next > u64::MAX { result.is_none() } else { result.is_some() && result.unwrap() as int == next }
}
}
