//! Resource-neutral composition of CPU and memory pressure folds.

use crate::pressure::machine::{self, Input, Output};
use crate::pressure::timestamps::install_pair;
use crate::{
    CpuPressure, CpuPressurePolicy, CpuPressureSample, CpuPressureTransition, MemoryPressure,
    MemoryPressurePolicy, PressureSample, PressureTransition,
};
use std::time::Instant;

/// Live pressure folds for one caller-owned resource entry.
#[derive(Debug, Default)]
pub struct PressureMonitor {
    cpu: CpuPressure,
    memory: MemoryPressure,
}

/// Durable edges produced by one pair of readings.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PressureEdges {
    pub cpu: Option<CpuPressureTransition>,
    pub memory: Option<PressureTransition>,
}

impl PressureMonitor {
    // formal: core — Fold CPU and memory readings independently and install each phase at its own sample time. | pressure::machine::pair
    pub fn evaluate(
        &mut self,
        cpu: &CpuPressureSample,
        memory: &PressureSample,
        cpu_policy: &CpuPressurePolicy,
        memory_policy: &MemoryPressurePolicy,
    ) -> PressureEdges {
        let outputs = machine::pair(
            self.cpu.reading(cpu, cpu_policy),
            self.memory.reading(memory, memory_policy),
        );
        self.install(outputs, cpu.at, memory.at)
    }

    // formal: core — Stop both folds at the given instant, reset each phase, and return their close edges. | pressure::machine::pair
    pub fn abandon(&mut self, at: Instant) -> PressureEdges {
        let outputs = machine::pair(
            Input::Stop(self.cpu.phase.elapsed(at)),
            Input::Stop(self.memory.phase.elapsed(at)),
        );
        self.install(outputs, at, at)
    }

    // formal: core — Install each fold using its own sampled instant and edge. | pressure::timestamps::install_pair
    fn install(
        &mut self,
        outputs: (Output, Output),
        cpu_at: Instant,
        memory_at: Instant,
    ) -> PressureEdges {
        let update = install_pair(
            (self.cpu.phase, cpu_at),
            (self.memory.phase, memory_at),
            outputs,
        );
        self.cpu.phase = update.cpu_phase;
        self.memory.phase = update.memory_phase;
        PressureEdges {
            cpu: update.cpu_edge,
            memory: update.memory_edge,
        }
    }
}
