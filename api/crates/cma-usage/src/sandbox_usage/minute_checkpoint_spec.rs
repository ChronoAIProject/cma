verus! {

pub open spec fn paced_cutoff_rule(now: u64, phase: u64, result: Option<u64>) -> bool {
    let matured = now as int - phase;
    let due = phase < 60 && matured >= 60;
    match result {
        Some(cutoff) => due && 0 < cutoff && cutoff % 60 == 0
            && cutoff <= matured < cutoff as int + 60,
        None => !due,
    }
}

pub open spec fn minute_record_rule(
    now: u64, cutoff: u64, created: u64, previous: Option<CheckpointWatermark>,
    source: (u64, u64), result: Option<u64>,
) -> bool {
    let advances = 0 < cutoff && (cutoff as int) % 60 == 0 && created <= cutoff && cutoff <= now
        && (previous is None || previous.unwrap().at < cutoff);
    let exact_source = previous is Some && previous.unwrap().source_sequence == source.0
        && previous.unwrap().source_revision == source.1;
    match result {
        None => !advances,
        Some(at) => advances && if exact_source { at == cutoff } else { at == now },
    }
}

}
