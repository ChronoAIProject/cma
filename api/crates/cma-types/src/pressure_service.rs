//! Resource-neutral composition of CPU and memory pressure folds.

use crate::pressure::machine::{self, Input};
use crate::{
    CpuPressure, CpuPressurePolicy, CpuPressureSample, CpuPressureTransition, MemoryPressure,
    MemoryPressurePolicy, PressureSample, PressureTransition,
};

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
        let ((c, processor), (m, bytes)) = machine::pair(
            self.cpu.reading(cpu, cpu_policy),
            self.memory.reading(memory, memory_policy),
        );
        self.cpu.phase.install(c, cpu.at);
        self.memory.phase.install(m, memory.at);
        PressureEdges {
            cpu: machine::cpu(processor),
            memory: machine::memory(bytes),
        }
    }

    // formal: core — Stop both folds at the given instant, reset each phase, and return their close edges. | pressure::machine::pair
    pub fn abandon(&mut self, at: std::time::Instant) -> PressureEdges {
        let ((c, processor), (m, bytes)) = machine::pair(
            Input::Stop(self.cpu.phase.elapsed(at)),
            Input::Stop(self.memory.phase.elapsed(at)),
        );
        self.cpu.phase.install(c, at);
        self.memory.phase.install(m, at);
        PressureEdges {
            cpu: machine::cpu(processor),
            memory: machine::memory(bytes),
        }
    }
}
