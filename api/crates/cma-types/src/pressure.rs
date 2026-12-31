//! Policy and state for sustained resource pressure.
#[cfg(verus_keep_ghost)]
include!("pressure_spec.rs");
use serde::{Deserialize, Serialize};
use std::time::Instant;
pub(crate) mod machine;
pub(crate) mod timestamps;
use machine::{EpisodeTransition, Input, Phase, Reading, Stamp};

/// When a runtime's memory counts as being under pressure, and when it stops.
///
/// The constructor refuses combinations that would turn a sustained signal
/// into repeated crossings. Fields stay private because their invariants are
/// relational rather than properties of any one number.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(into = "PressurePolicyWire"))]
#[cfg_attr(not(verus_keep_ghost), serde(try_from = "PressurePolicyWire"))]
pub struct MemoryPressurePolicy {
    enter_permille: u16,
    exit_permille: u16,
    enter_samples: u16,
    exit_samples: u16,
    settle_seconds: u32,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
impl MemoryPressurePolicy {
    /// The narrowest accepted hysteresis band, in permille.
    const MIN_BAND: u16 = 50;
    /// The shortest accepted floor beneath a close, in seconds.
    const MIN_SETTLE: u32 = 60;
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures policy_result(enter_permille, exit_permille, enter_samples, exit_samples, settle_seconds, r)))]
    pub fn new(
        enter_permille: u16,
        exit_permille: u16,
        enter_samples: u16,
        exit_samples: u16,
        settle_seconds: u32,
    ) -> Result<Self, InvalidPressurePolicy> {
        if !(1..=1000).contains(&enter_permille) {
            return Err(InvalidPressurePolicy::ThresholdOutOfRange {
                got: enter_permille,
            });
        }
        let width = enter_permille.saturating_sub(exit_permille);
        if width < Self::MIN_BAND {
            return Err(InvalidPressurePolicy::BandTooNarrow {
                enter: enter_permille,
                exit: exit_permille,
                width,
                min: Self::MIN_BAND,
            });
        }
        if enter_samples < 2 {
            return Err(InvalidPressurePolicy::EntryIsACrossing { got: enter_samples });
        }
        if exit_samples < enter_samples {
            return Err(InvalidPressurePolicy::LeavingIsEasierThanEntering {
                enter: enter_samples,
                exit: exit_samples,
            });
        }
        if settle_seconds < Self::MIN_SETTLE {
            return Err(InvalidPressurePolicy::SettleTooShort {
                got: settle_seconds,
                min: Self::MIN_SETTLE,
            });
        }
        Ok(Self {
            enter_permille,
            exit_permille,
            enter_samples,
            exit_samples,
            settle_seconds,
        })
    }
    // Projection — Return the constructor setting enter_permille unchanged.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reads_enter_permille(self, r)))]
    pub fn enter_permille(self) -> u16 {
        self.enter_permille
    }
    // Projection — Return the constructor setting exit_permille unchanged.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reads_exit_permille(self, r)))]
    pub fn exit_permille(self) -> u16 {
        self.exit_permille
    }
    // Projection — Return the constructor setting enter_samples unchanged.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reads_enter_samples(self, r)))]
    pub fn enter_samples(self) -> u16 {
        self.enter_samples
    }
    // Projection — Return the constructor setting exit_samples unchanged.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reads_exit_samples(self, r)))]
    pub fn exit_samples(self) -> u16 {
        self.exit_samples
    }
    // Projection — Return the constructor setting settle_seconds unchanged.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reads_settle_seconds(self, r)))]
    pub fn settle_seconds(self) -> u32 {
        self.settle_seconds
    }
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
impl Default for MemoryPressurePolicy {
    /// The shipped signal requires five entry samples, fifteen exit samples,
    /// and a 120-second floor. At a two-second cadence an episode therefore
    /// takes at least 160 seconds to open, settle, and close.
    // Rule — The default policy documentation specifies five entry and fifteen exit readings and a 120 second floor.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures shipped(r)))]
    fn default() -> Self {
        Self::new(800, 700, 5, 15, 120).expect("the shipped pressure policy is valid")
    }
}
/// When a runtime's processor use counts as sustained pressure.
///
/// CPU and memory use the same validated hysteresis and dwell contract. The
/// alias keeps the settings independently named without duplicating a policy
/// whose invariants and wire form are identical.
pub type CpuPressurePolicy = MemoryPressurePolicy;
#[derive(Debug, Clone, Copy)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(verus_keep_ghost, verus_verify)]
struct PressurePolicyWire {
    enter_permille: u16,
    exit_permille: u16,
    enter_samples: u16,
    exit_samples: u16,
    settle_seconds: u32,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
impl From<MemoryPressurePolicy> for PressurePolicyWire {
    // Projection — The wire form carries all five policy settings in order.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures encode_policy(value, wire_fields(r))))]
    fn from(value: MemoryPressurePolicy) -> Self {
        Self {
            enter_permille: value.enter_permille,
            exit_permille: value.exit_permille,
            enter_samples: value.enter_samples,
            exit_samples: value.exit_samples,
            settle_seconds: value.settle_seconds,
        }
    }
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
impl TryFrom<PressurePolicyWire> for MemoryPressurePolicy {
    type Error = InvalidPressurePolicy;
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures decode_policy(wire_fields(value), r)))]
    fn try_from(value: PressurePolicyWire) -> Result<Self, Self::Error> {
        Self::new(
            value.enter_permille,
            value.exit_permille,
            value.enter_samples,
            value.exit_samples,
            value.settle_seconds,
        )
    }
}
/// A memory-pressure policy was refused, and which rule refused it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum InvalidPressurePolicy {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("the entry threshold must be between 1 and 1000 permille, got {got}")
    )]
    ThresholdOutOfRange { got: u16 },
    #[cfg_attr(not(verus_keep_ghost), error(
        "the hysteresis band must be at least {min} permille wide; {enter} over {exit} is {width}"
    ))]
    BandTooNarrow {
        enter: u16,
        exit: u16,
        width: u16,
        min: u16,
    },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("entering takes at least 2 consecutive samples, got {got}")
    )]
    EntryIsACrossing { got: u16 },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("leaving must take at least as many samples as entering; {exit} against {enter}")
    )]
    LeavingIsEasierThanEntering { enter: u16, exit: u16 },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("the settle floor must be at least {min}s, got {got}s")
    )]
    SettleTooShort { got: u32, min: u32 },
}
/// One reading, reduced to what the pressure fold needs and an edge carries.
#[derive(Debug, Clone)]
pub struct PressureSample {
    /// Occupancy of the limit in permille, when a limit was reported.
    pub occupancy_permille: Option<u16>,
    /// Bytes in use at this reading.
    pub used_bytes: u64,
    /// The limit the reading was measured against.
    pub limit_bytes: Option<u64>,
    /// When the reading was taken, monotonically.
    pub at: Instant,
}
/// One processor reading, reduced to what the pressure fold needs.
#[derive(Debug, Clone)]
pub struct CpuPressureSample {
    /// Occupancy of the reported processor limit, in permille.
    pub occupancy_permille: Option<u16>,
    /// Processor use over the reading interval, in thousandths of one core.
    pub used_millis: u32,
    /// The processor limit the reading was measured against.
    pub limit_millis: Option<u32>,
    /// When the reading was taken, monotonically.
    pub at: Instant,
}
/// A runtime's current memory-pressure fold.
///
/// This state belongs to a live entry and is never stored. Only the two edges
/// it produces belong in durable history.
#[derive(Debug, Default)]
pub struct MemoryPressure {
    pub(crate) phase: Phase<Instant>,
}
/// A runtime's current processor-pressure fold.
///
/// Like memory pressure, this state is live-only. Only its opening and closing
/// edges belong in durable history.
#[derive(Debug, Default)]
pub struct CpuPressure {
    pub(crate) phase: Phase<Instant>,
}
impl Default for Phase<Instant> {
    // formal: no decision — Create the initial quiet phase with no preceding readings.
    fn default() -> Self {
        Self::Quiet { above: 0 }
    }
}
/// The only two durable edges the fold produces.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PressureTransition {
    Opened {
        used_bytes: u64,
        limit_bytes: u64,
        occupancy_permille: u16,
    },
    Closed {
        peak_bytes: u64,
        limit_bytes: u64,
        peak_permille: u16,
        duration_seconds: u32,
    },
}
/// The only two durable processor-pressure edges the fold produces.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CpuPressureTransition {
    Opened {
        used_millis: u32,
        limit_millis: u32,
        occupancy_permille: u16,
    },
    Closed {
        peak_millis: u32,
        limit_millis: u32,
        peak_permille: u16,
        duration_seconds: u32,
    },
}

impl Phase<Instant> {
    // Subtract before rounding. A backwards reading contributes zero elapsed time.
    // formal: core — Compute whole elapsed seconds for saved timestamps, using zero for backwards readings. | pressure::machine::Phase::map_times
    pub(crate) fn elapsed(self, at: Instant) -> Phase<u64> {
        let seconds = |t| at.duration_since(t).as_secs();
        self.map_times(seconds, seconds)
    }

    // formal: core — Resolve Keep and Now against prior opening and settling times, and install the next phase. | pressure::timestamps::install_timestamps
    pub(crate) fn install(&mut self, next: Phase<Stamp>, at: Instant) {
        *self = timestamps::install_timestamps(*self, next, at);
    }
}

impl MemoryPressure {
    // formal: core — Copy byte counts and convert the sample clock. | pressure::machine::Phase::map_times
    pub(crate) fn reading(&self, sample: &PressureSample, policy: &MemoryPressurePolicy) -> Input {
        Input::Read(
            self.phase.elapsed(sample.at),
            Reading {
                occupancy_permille: sample.occupancy_permille,
                used: sample.used_bytes,
                limit: sample.limit_bytes,
            },
            *policy,
        )
    }

    /// Fold one reading, returning only an episode edge.
    // formal: core — Fold a memory reading, install its phase, and return only the memory edge. | pressure::machine::step
    pub fn evaluate(
        &mut self,
        sample: &PressureSample,
        policy: &MemoryPressurePolicy,
    ) -> Option<PressureTransition> {
        let (next, edge) = machine::step(self.reading(sample, policy));
        self.phase.install(next, sample.at);
        machine::memory(edge)
    }

    /// Close an open episode immediately when its live entry stops serving.
    // formal: core — Stop the memory fold at the given instant, reset its phase, and return any close edge. | pressure::machine::stop
    pub fn abandon(&mut self, at: Instant) -> Option<PressureTransition> {
        let (next, edge) = machine::stop(self.phase.elapsed(at));
        self.phase.install(next, at);
        machine::memory(edge)
    }
}

impl CpuPressure {
    // formal: core — Widen the processor amounts and convert the sample clock. | pressure::machine::Phase::map_times
    pub(crate) fn reading(&self, sample: &CpuPressureSample, policy: &CpuPressurePolicy) -> Input {
        Input::Read(
            self.phase.elapsed(sample.at),
            Reading {
                occupancy_permille: sample.occupancy_permille,
                used: u64::from(sample.used_millis),
                limit: sample.limit_millis.map(u64::from),
            },
            *policy,
        )
    }

    /// Fold one reading, returning only an episode edge.
    // formal: core — Fold a CPU reading, install its phase, and return only the CPU edge. | pressure::machine::step
    pub fn evaluate(
        &mut self,
        sample: &CpuPressureSample,
        policy: &CpuPressurePolicy,
    ) -> Option<CpuPressureTransition> {
        let (next, edge) = machine::step(self.reading(sample, policy));
        self.phase.install(next, sample.at);
        machine::cpu(edge)
    }

    /// Close an open episode immediately when its live entry stops serving.
    // formal: core — Stop the CPU fold at the given instant, reset its phase, and return any close edge. | pressure::machine::stop
    pub fn abandon(&mut self, at: Instant) -> Option<CpuPressureTransition> {
        let (next, edge) = machine::stop(self.phase.elapsed(at));
        self.phase.install(next, at);
        machine::cpu(edge)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures cpu_edge(edge_fields(transition), r)))]
fn cpu_transition(transition: EpisodeTransition) -> CpuPressureTransition {
    match transition {
        EpisodeTransition::Opened {
            used,
            limit,
            occupancy_permille,
        } => CpuPressureTransition::Opened {
            used_millis: used as u32,
            limit_millis: limit as u32,
            occupancy_permille,
        },
        EpisodeTransition::Closed {
            peak,
            limit,
            peak_permille,
            duration_seconds,
        } => CpuPressureTransition::Closed {
            peak_millis: peak as u32,
            limit_millis: limit as u32,
            peak_permille,
            duration_seconds,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::Phase;
    use std::cell::RefCell;

    #[test]
    fn map_times_calls_only_present_fields_in_order() {
        let open = |settling_since| Phase::Open {
            opened_at: Box::new(31),
            limit: 101,
            peak_permille: 844,
            peak: 83,
            below: 2,
            returning: 1,
            settling_since,
        };
        for (phase, expected_calls, expected_times) in [
            (Phase::Quiet { above: 9 }, &[][..], (None, None)),
            (open(None), &[("opening", 31)][..], (Some("open"), None)),
            (
                open(Some(Box::new(57))),
                &[("opening", 31), ("settling", 57)][..],
                (Some("open"), Some("timer")),
            ),
        ] {
            let calls = RefCell::new(Vec::new());
            // Returning these owned strings makes both callbacks FnOnce-only.
            let opening = String::from("open");
            let settling = String::from("timer");
            let converted = phase.map_times(
                |at| {
                    calls.borrow_mut().push(("opening", *at));
                    opening
                },
                |at| {
                    calls.borrow_mut().push(("settling", *at));
                    settling
                },
            );

            assert_eq!(calls.into_inner().as_slice(), expected_calls);
            let times = match converted {
                Phase::Quiet { above } => {
                    assert_eq!(above, 9);
                    (None, None)
                }
                Phase::Open {
                    opened_at,
                    settling_since,
                    ..
                } => (Some(opened_at), settling_since),
            };
            assert_eq!((times.0.as_deref(), times.1.as_deref()), expected_times);
        }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for MemoryPressurePolicy { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for MemoryPressurePolicy { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for InvalidPressurePolicy { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for InvalidPressurePolicy { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
