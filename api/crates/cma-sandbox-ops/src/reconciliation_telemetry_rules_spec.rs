verus! {

pub open spec fn phase_slot_rule(phase: Phase, slot: usize) -> bool {
    match slot {
        0 => phase == Phase::Inventory,
        1 => phase == Phase::Authority,
        2 => phase == Phase::OrphanInventory,
        3 => phase == Phase::OrphanAuthority,
        4 => phase == Phase::Runtimes,
        5 => phase == Phase::HomeInventory,
        6 => phase == Phase::PlatformSpend,
        7 => phase == Phase::Policy,
        8 => phase == Phase::Candidates,
        9 => phase == Phase::Profiles,
        10 => phase == Phase::ManualUpdate,
        11 => phase == Phase::IdlePause,
        12 => phase == Phase::Complete,
        _ => false,
    }
}

pub open spec fn phase_at_rule(slot: usize, result: Option<Phase>) -> bool {
    match result {
        None => slot >= PHASE_COUNT,
        Some(phase) => phase_slot_rule(phase, slot),
    }
}

pub open spec fn telemetry_counter_rule(total: u128, result: (u64, bool)) -> bool {
    result.0 as int == total as int % (u64::MAX as int + 1)
        && (result.1 <==> total as int > u64::MAX as int)
}

pub open spec fn telemetry_millis_rule(nanos: u128, result: u64) -> bool {
    result as int == (nanos as int / 1_000_000) % (u64::MAX as int + 1)
}

pub open spec fn next_attempt_rule(previous: u64, result: (u128, bool)) -> bool {
    result.0 as int - previous as int == 1 && (result.1 <==> previous == 0)
}

pub open spec fn recorded_sample_rule(
    before: Sample, sweep_items: u64, elapsed: u128, items: u64, result: (u128, u128, u128, u128),
) -> bool {
    &&& result.0 as int - before.nanos as int == elapsed as int
    &&& result.1 as int - before.operations as int == 1
    &&& result.2 as int - before.items as int == items as int
    &&& result.3 as int - sweep_items as int == items as int
}

pub open spec fn duration_parts_rule(nanos: u128, result: Option<(u64, u32)>) -> bool {
    match result {
        None => nanos as int >= (u64::MAX as int + 1) * NANOS_PER_SECOND as int,
        Some((seconds, subsecond)) => (subsecond as int) < (NANOS_PER_SECOND as int)
            && seconds as int * NANOS_PER_SECOND as int + subsecond as int == nanos as int,
    }
}

pub open spec fn phase_progress_rule(phase: Phase, operations: u64, result: bool) -> bool {
    result <==> operations > 0 && phase != Phase::PlatformSpend && phase != Phase::Complete
}

pub open spec fn sweep_completed_rule(reason: &str, result: bool) -> bool {
    result <==> reason@ == "complete"@
}

pub open spec fn scope_sample_rule(samples: Seq<Sample>, scope: Scope, result: ScopeSample) -> bool {
    match scope {
        Scope::Shard => {
            &&& result.items as int == samples[1].items as int + samples[8].items as int
            &&& result.nanos as int == samples[1].nanos as int + samples[8].nanos as int
            &&& (result.observed <==> samples[1].operations != 0 || samples[8].operations != 0)
        },
        Scope::Global => {
            &&& result.items as int == samples[2].items as int + samples[3].items as int + samples[4].items as int + samples[5].items as int
            &&& result.nanos as int == samples[2].nanos as int + samples[3].nanos as int + samples[4].nanos as int + samples[5].nanos as int
            &&& (result.observed <==> samples[2].operations != 0 || samples[3].operations != 0 || samples[4].operations != 0 || samples[5].operations != 0)
        },
    }
}

pub open spec fn prefix_items(samples: Seq<Sample>, end: nat) -> int
    decreases end,
{
    if end == 0 || end > samples.len() {
        0
    } else {
        prefix_items(samples, (end - 1) as nat) + samples[end - 1].items as int
    }
}

pub open spec fn attempt_items_rule(samples: Seq<Sample>, result: u128) -> bool {
    result as int == prefix_items(samples, samples.len())
}

}
