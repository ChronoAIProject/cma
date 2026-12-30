//! One pressure fold. Clock fields hold elapsed whole seconds on input and
//! stamp instructions on output. A missing field clears the corresponding timer.
use super::{cpu_transition, CpuPressureTransition, MemoryPressurePolicy, PressureTransition};

#[cfg(verus_keep_ghost)]
include!("machine_spec.rs");

#[derive(Debug, Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Phase<T> {
    /// No episode. Count consecutive readings at or above entry.
    Quiet { above: u16 },
    Open {
        opened_at: T,
        limit: u64,
        peak_permille: u16,
        peak: u64,
        /// Consecutive readings strictly below exit.
        below: u16,
        /// Consecutive entry-level readings while a close is pending.
        returning: u16,
        /// Set when the exit dwell completes.
        settling_since: Option<T>,
    },
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Stamp {
    Keep,
    Now,
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Reading {
    pub occupancy_permille: Option<u16>,
    pub used: u64,
    pub limit: Option<u64>,
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Input {
    Read(Phase<u64>, Reading, MemoryPressurePolicy),
    Stop(Phase<u64>),
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EpisodeTransition {
    Opened {
        used: u64,
        limit: u64,
        occupancy_permille: u16,
    },
    Closed {
        peak: u64,
        limit: u64,
        peak_permille: u16,
        duration_seconds: u32,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl<T> Phase<T> {
    // Rule — Convert the opening time only for an open phase and the settling time only when present.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => requires pressure_callbacks_ready(self, opened, since), ensures pressure_times_mapped(self, opened, since, r)))]
    pub fn map_times<U>(self, opened: impl FnOnce(T) -> U, since: impl FnOnce(T) -> U) -> Phase<U> {
        match self {
            Self::Quiet { above } => Phase::Quiet { above },
            Self::Open {
                opened_at,
                limit,
                peak_permille,
                peak,
                below,
                returning,
                settling_since,
            } => Phase::Open {
                opened_at: opened(opened_at),
                limit,
                peak_permille,
                peak,
                below,
                returning,
                settling_since: settling_since.map(since),
            },
        }
    }
}

pub type Output = (Phase<Stamp>, Option<EpisodeTransition>);

/// Stop discards even a partial entry streak. Only a live episode has a final edge.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures stopped(state, r)))]
pub fn stop(state: Phase<u64>) -> Output {
    let edge = match state {
        Phase::Quiet { .. } => None,
        Phase::Open {
            opened_at: age,
            peak,
            limit,
            peak_permille,
            ..
        } => Some(EpisodeTransition::Closed {
            peak,
            limit,
            peak_permille,
            duration_seconds: (age % 4_294_967_296) as u32,
        }),
    };
    (Phase::Quiet { above: 0 }, edge)
}

/// Missing values pause the fold, including a pending close. A complete
/// reading contributes to both peaks before it can cancel or finish a close.
#[cfg_attr(verus_keep_ghost, verus_spec(r => requires valid(input), ensures stepped(input, r)))]
pub fn step(input: Input) -> Output {
    let (state, sample, policy) = match input {
        Input::Stop(state) => return stop(state),
        Input::Read(state, sample, policy) => (state, sample, policy),
    };
    match state {
        Phase::Quiet { above } => {
            let (Some(occupancy), Some(limit)) = (sample.occupancy_permille, sample.limit) else {
                return (Phase::Quiet { above }, None);
            };
            let above = if occupancy >= policy.enter_permille {
                above.saturating_add(1)
            } else {
                0
            };
            if above < policy.enter_samples {
                return (Phase::Quiet { above }, None);
            }
            let phase = Phase::Open {
                opened_at: Stamp::Now,
                limit,
                peak_permille: occupancy,
                peak: sample.used,
                below: 0,
                returning: 0,
                settling_since: None,
            };
            let edge = EpisodeTransition::Opened {
                used: sample.used,
                limit,
                occupancy_permille: occupancy,
            };
            (phase, Some(edge))
        }
        Phase::Open {
            opened_at: age,
            limit,
            mut peak_permille,
            mut peak,
            mut below,
            mut returning,
            settling_since,
        } => {
            let mut timer = if settling_since.is_some() {
                Some(Stamp::Keep)
            } else {
                None
            };
            if let (Some(occupancy), Some(_)) = (sample.occupancy_permille, sample.limit) {
                peak = peak.max(sample.used);
                peak_permille = peak_permille.max(occupancy);
                returning = if timer.is_some() && occupancy >= policy.enter_permille {
                    returning.saturating_add(1)
                } else {
                    0
                };
                below = if occupancy < policy.exit_permille {
                    below.saturating_add(1)
                } else {
                    0
                };
                if returning >= policy.enter_samples {
                    // A sustained return wins even on the deadline.
                    timer = None;
                    returning = 0;
                } else if let Some(elapsed) = settling_since {
                    if elapsed >= u64::from(policy.settle_seconds) {
                        let edge = EpisodeTransition::Closed {
                            peak,
                            limit,
                            peak_permille,
                            duration_seconds: (age % 4_294_967_296) as u32,
                        };
                        return (Phase::Quiet { above: 0 }, Some(edge));
                    }
                } else if below >= policy.exit_samples {
                    timer = Some(Stamp::Now);
                }
            }
            let phase = Phase::Open {
                opened_at: Stamp::Keep,
                limit,
                peak_permille,
                peak,
                below,
                returning,
                settling_since: timer,
            };
            (phase, None)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures memory_edge(edge, r)))]
pub fn memory(edge: Option<EpisodeTransition>) -> Option<PressureTransition> {
    match edge {
        None => None,
        Some(EpisodeTransition::Opened {
            used,
            limit,
            occupancy_permille,
        }) => Some(PressureTransition::Opened {
            used_bytes: used,
            limit_bytes: limit,
            occupancy_permille,
        }),
        Some(EpisodeTransition::Closed {
            peak,
            limit,
            peak_permille,
            duration_seconds,
        }) => Some(PressureTransition::Closed {
            peak_bytes: peak,
            limit_bytes: limit,
            peak_permille,
            duration_seconds,
        }),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures processor_edge(edge, r)))]
pub fn cpu(edge: Option<EpisodeTransition>) -> Option<CpuPressureTransition> {
    edge.map(cpu_transition)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => requires valid(processor), valid(bytes), ensures paired(processor, bytes, r)))]
pub fn pair(processor: Input, bytes: Input) -> (Output, Output) {
    (step(processor), step(bytes))
}
