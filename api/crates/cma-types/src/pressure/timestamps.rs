use super::machine::{self, Output, Phase, Stamp};
use super::{CpuPressureTransition, PressureTransition};

#[cfg(verus_keep_ghost)]
include!("timestamps_spec.rs");

// Rule — Keep selects the previous time and Now selects the supplied time.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures pressure_stamp_selected(action, previous, at, r)))]
pub fn select_timestamp<T>(action: Stamp, previous: T, at: T) -> T {
    match action {
        Stamp::Keep => previous,
        Stamp::Now => at,
    }
}

// Rule — Resolve the next phase against its own saved times, falling back to the reading time for a missing prior stamp.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures pressure_timestamps_installed(old, next, at, r)))]
pub fn install_timestamps<T: Copy>(old: Phase<T>, next: Phase<Stamp>, at: T) -> Phase<T> {
    let (opened, since) = match old {
        Phase::Quiet { .. } => (at, at),
        Phase::Open {
            opened_at,
            settling_since,
            ..
        } => (opened_at, settling_since.unwrap_or(at)),
    };
    next.map_times(
        #[cfg_attr(verus_keep_ghost, verus_spec(r: T => ensures r == (if action == Stamp::Keep { opened } else { at })))]
        |action| select_timestamp(action, opened, at),
        #[cfg_attr(verus_keep_ghost, verus_spec(r: T => ensures r == (if action == Stamp::Keep { since } else { at })))]
        |action| select_timestamp(action, since, at),
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MonitorUpdate<T> {
    pub cpu_phase: Phase<T>,
    pub memory_phase: Phase<T>,
    pub cpu_edge: Option<CpuPressureTransition>,
    pub memory_edge: Option<PressureTransition>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures monitor_update(cpu, memory, outputs, r)))]
pub fn install_pair<T: Copy>(
    cpu: (Phase<T>, T),
    memory: (Phase<T>, T),
    outputs: (Output, Output),
) -> MonitorUpdate<T> {
    let ((cpu_phase, cpu_edge), (memory_phase, memory_edge)) = outputs;
    MonitorUpdate {
        cpu_phase: install_timestamps(cpu.0, cpu_phase, cpu.1),
        memory_phase: install_timestamps(memory.0, memory_phase, memory.1),
        cpu_edge: machine::cpu(cpu_edge),
        memory_edge: machine::memory(memory_edge),
    }
}
