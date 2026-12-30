use vstd::prelude::*;
verus! {
// The constructor promises to keep all five settings. This view exposes them
// to proof clients without making the product fields public.
pub closed spec fn settings(p: MemoryPressurePolicy) -> (u16, u16, u16, u16, u32) {
    (p.enter_permille, p.exit_permille, p.enter_samples, p.exit_samples, p.settle_seconds)
}

// The limits and error payloads come from InvalidPressurePolicy's messages.
// Check the threshold first, then width, entry count, exit count and dwell.
// Use mathematical differences so a reversed band cannot wrap into a valid one.
pub open spec fn policy_result(
    high: u16, low: u16, enter: u16, exit: u16, seconds: u32,
    result: Result<MemoryPressurePolicy, InvalidPressurePolicy>,
) -> bool {
    let in_range = 1 <= high <= 1000;
    let wide = low + 50 <= high;
    let sustained = enter >= 2;
    let symmetric = exit >= enter;
    let dwell = seconds >= 60;
    let width = if high < low { 0int } else { high - low };
    &&& result.is_ok() == (in_range && wide && sustained && symmetric && dwell)
    &&& result.is_ok() ==> settings(result->Ok_0) == (high, low, enter, exit, seconds)
    &&& (result == Err(InvalidPressurePolicy::ThresholdOutOfRange { got: high }))
        == !in_range
    &&& (result == Err(InvalidPressurePolicy::BandTooNarrow {
        enter: high, exit: low, width: width as u16, min: 50,
    })) == (in_range && !wide)
    &&& (result == Err(InvalidPressurePolicy::EntryIsACrossing { got: enter }))
        == (in_range && wide && !sustained)
    &&& (result == Err(InvalidPressurePolicy::LeavingIsEasierThanEntering { enter, exit }))
        == (in_range && wide && sustained && !symmetric)
    &&& (result == Err(InvalidPressurePolicy::SettleTooShort { got: seconds, min: 60 }))
        == (in_range && wide && sustained && symmetric && !dwell)
}

// The shipped dwell is five entries, fifteen exits and a 120 second floor.
// The documented default uses the 800/700 permille hysteresis band.
pub open spec fn shipped(p: MemoryPressurePolicy) -> bool {
    settings(p) == (800u16, 700u16, 5u16, 15u16, 120u32)
}

pub open spec fn reads_enter_permille(p: MemoryPressurePolicy, r: u16) -> bool {
    r == settings(p).0
}

pub open spec fn reads_exit_permille(p: MemoryPressurePolicy, r: u16) -> bool {
    r == settings(p).1
}

pub open spec fn reads_enter_samples(p: MemoryPressurePolicy, r: u16) -> bool {
    r == settings(p).2
}

pub open spec fn reads_exit_samples(p: MemoryPressurePolicy, r: u16) -> bool {
    r == settings(p).3
}

pub open spec fn reads_settle_seconds(p: MemoryPressurePolicy, r: u32) -> bool {
    r == settings(p).4
}

// Both conversions use PressurePolicyWire's five fields in declaration order.
#[allow(private_interfaces)]
pub closed spec fn wire_fields(w: PressurePolicyWire) -> (u16, u16, u16, u16, u32) {
    (w.enter_permille, w.exit_permille, w.enter_samples, w.exit_samples, w.settle_seconds)
}

pub open spec fn encode_policy(p: MemoryPressurePolicy, fields: (u16, u16, u16, u16, u32)) -> bool {
    fields == settings(p)
}

pub open spec fn decode_policy(fields: (u16, u16, u16, u16, u32),
    r: Result<MemoryPressurePolicy, InvalidPressurePolicy>) -> bool {
    policy_result(fields.0, fields.1, fields.2, fields.3, fields.4, r)
}

// The two CPU edges carry the opening amount or the peak respectively.
// Amounts and the limit use the low 32 bits. The close keeps its duration.
spec fn edge_fields(t: EpisodeTransition) -> (bool, u64, u64, u16, u32) {
    match t {
        EpisodeTransition::Opened { used, limit, occupancy_permille } =>
            (true, used, limit, occupancy_permille, 0),
        EpisodeTransition::Closed { peak, limit, peak_permille, duration_seconds } =>
            (false, peak, limit, peak_permille, duration_seconds),
    }
}

pub open spec fn cpu_edge(input: (bool, u64, u64, u16, u32), r: CpuPressureTransition) -> bool {
    let amount = input.1 as u32;
    let limit = input.2 as u32;
    match r {
        CpuPressureTransition::Opened { used_millis, limit_millis, occupancy_permille } =>
            input.0 && used_millis == amount && limit_millis == limit && occupancy_permille == input.3,
        CpuPressureTransition::Closed { peak_millis, limit_millis, peak_permille, duration_seconds } =>
            !input.0 && peak_millis == amount && limit_millis == limit && peak_permille == input.3
                && duration_seconds == input.4,
    }
}

// Connect the standard conversion traits to the same exact postconditions.
impl vstd::std_specs::convert::FromSpecImpl<MemoryPressurePolicy> for PressurePolicyWire {
    open spec fn obeys_from_spec() -> bool { true }
    closed spec fn from_spec(p: MemoryPressurePolicy) -> Self {
        choose |w: Self| #[trigger] encode_policy(p, wire_fields(w))
    }
}

impl vstd::std_specs::convert::TryFromSpecImpl<PressurePolicyWire> for MemoryPressurePolicy {
    open spec fn obeys_try_from_spec() -> bool { true }
    closed spec fn try_from_spec(w: PressurePolicyWire) -> Result<Self, InvalidPressurePolicy> {
        choose |r: Result<Self, InvalidPressurePolicy>| decode_policy(wire_fields(w), r)
    }
}
}

// Export the real functions to proof clients only.
pub mod pressure_proofs {
    pub use super::machine::*;
    pub use super::timestamps::*;
}
