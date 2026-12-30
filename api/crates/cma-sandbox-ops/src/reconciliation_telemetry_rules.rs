//! Arithmetic and publication choices for reconciliation telemetry.
use crate::rules::Phase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconciliation_telemetry_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PHASE_COUNT: usize = 13;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const NANOS_PER_SECOND: u128 = 1_000_000_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_DURATION_NANOS: u128 = (u64::MAX as u128 + 1) * NANOS_PER_SECOND - 1;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sample {
    pub items: u64,
    pub nanos: u128,
    pub operations: u64,
}

// Rule — The phase has exactly one stable slot in the attempt's sample array.
#[cfg_attr(verus_keep_ghost, verus_spec(slot => ensures phase_slot_rule(phase, slot)))]
pub fn phase_slot(phase: Phase) -> usize {
    phase as usize
}

// Rule — Read the phase in that stable slot, refusing an index outside the sample array.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures phase_at_rule(slot, result)))]
pub fn phase_at(slot: usize) -> Option<Phase> {
    Some(match slot {
        0 => Phase::Inventory,
        1 => Phase::Authority,
        2 => Phase::OrphanInventory,
        3 => Phase::OrphanAuthority,
        4 => Phase::Runtimes,
        5 => Phase::HomeInventory,
        6 => Phase::PlatformSpend,
        7 => Phase::Policy,
        8 => Phase::Candidates,
        9 => Phase::Profiles,
        10 => Phase::ManualUpdate,
        11 => Phase::IdlePause,
        12 => Phase::Complete,
        _ => return None,
    })
}

// Rule — Detect overflow separately from the count modulo 2^64.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures telemetry_counter_rule(total, result)))]
pub fn telemetry_counter(total: u128) -> (u64, bool) {
    let wrapped = (total % (u64::MAX as u128 + 1)) as u64;
    (wrapped, total > u64::MAX as u128)
}

// Rule — Truncate fractional milliseconds, then narrow modulo 2^64 for telemetry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures telemetry_millis_rule(nanos, result)))]
pub fn telemetry_millis(nanos: u128) -> u64 {
    telemetry_counter(nanos / 1_000_000).0
}

// Rule — The start event follows only the next attempt numbered one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures next_attempt_rule(previous, result)))]
pub fn next_attempt(previous: u64) -> (u128, bool) {
    let number = previous as u128 + 1;
    (number, number == 1)
}

// Rule — A pending operation adds its elapsed time and items to one phase and its items to the sweep.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires before.nanos <= MAX_DURATION_NANOS, elapsed <= MAX_DURATION_NANOS,
    ensures recorded_sample_rule(before, sweep_items, elapsed, items, result)
))]
pub fn recorded_sample(
    before: Sample,
    sweep_items: u64,
    elapsed: u128,
    items: u64,
) -> (u128, u128, u128, u128) {
    (
        before.nanos + elapsed,
        before.operations as u128 + 1,
        before.items as u128 + items as u128,
        sweep_items as u128 + items as u128,
    )
}

// Rule — Return the representable Duration parts, or refuse any total beyond its range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures duration_parts_rule(nanos, result)))]
pub fn duration_parts(nanos: u128) -> Option<(u64, u32)> {
    if nanos > MAX_DURATION_NANOS {
        None
    } else {
        Some((
            (nanos / NANOS_PER_SECOND) as u64,
            (nanos % NANOS_PER_SECOND) as u32,
        ))
    }
}

// Rule — Show phase progress only for sampled phases outside Platform Spend and Complete.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures phase_progress_rule(phase, operations, result)))]
pub fn phase_progress(phase: Phase, operations: u64) -> bool {
    operations != 0 && !matches!(phase, Phase::PlatformSpend | Phase::Complete)
}

// Rule — Preserve attempt-only logging for every reason except the exact completion tag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_completed_rule(reason, result)))]
pub fn sweep_completed(reason: &str) -> bool {
    reason == "complete"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Shard,
    Global,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScopeSample {
    pub items: u128,
    pub nanos: u128,
    pub observed: bool,
}

// Rule — Report totals and an emission bit from exactly the phases selected by the scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall|i: int| 0 <= i < PHASE_COUNT ==> #[trigger] samples@[i].nanos <= MAX_DURATION_NANOS,
    ensures scope_sample_rule(samples@, scope, result)
))]
pub fn scope_sample(samples: &[Sample; PHASE_COUNT], scope: Scope) -> ScopeSample {
    let (a, b, c, d) = match scope {
        Scope::Shard => (
            samples[phase_slot(Phase::Authority)],
            samples[phase_slot(Phase::Candidates)],
            Sample {
                items: 0,
                nanos: 0,
                operations: 0,
            },
            Sample {
                items: 0,
                nanos: 0,
                operations: 0,
            },
        ),
        Scope::Global => (
            samples[phase_slot(Phase::OrphanInventory)],
            samples[phase_slot(Phase::OrphanAuthority)],
            samples[phase_slot(Phase::Runtimes)],
            samples[phase_slot(Phase::HomeInventory)],
        ),
    };
    ScopeSample {
        items: a.items as u128 + b.items as u128 + c.items as u128 + d.items as u128,
        nanos: a.nanos + b.nanos + c.nanos + d.nanos,
        observed: a.operations > 0 || b.operations > 0 || c.operations > 0 || d.operations > 0,
    }
}

// Rule — The attempt total includes all recorded items, even in phases excluded from phase progress.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attempt_items_rule(samples@, result)))]
pub fn attempt_items(samples: &[Sample; PHASE_COUNT]) -> u128 {
    let mut index = 0;
    let mut sum = 0u128;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= PHASE_COUNT,
        sum as int <= index as int * u64::MAX as int,
        sum as int == prefix_items(samples@, index as nat),
        decreases PHASE_COUNT - index,
    ))]
    while index < PHASE_COUNT {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(prefix_items, 2);
            assert(prefix_items(samples@, (index + 1) as nat)
                == prefix_items(samples@, index as nat) + samples@[index as int].items as int);
        }
        sum += samples[index].items as u128;
        index += 1;
    }
    sum
}
