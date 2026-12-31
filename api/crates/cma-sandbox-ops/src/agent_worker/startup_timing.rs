//! Bounded identity and duration only; never retain runtime payloads or credentials.
use layer2_core::sandbox::Agent;
use layer2_core::AgentId;
use std::time::Instant;

pub use crate::rules::StartupPhaseDurations;
use crate::rules::{finish_startup_phases, record_startup_phase};

pub struct StartupTiming {
    agent_id: AgentId,
    started: Instant,
    last: Instant,
    durations: StartupPhaseDurations,
}

impl StartupTiming {
    // formal: blocked — Legacy Agent identifier clone and two Instant clock samples initialize telemetry | skill_cases::startup_timing_records_only_observed_phases
    pub fn new(agent: &Agent) -> Self {
        Self {
            agent_id: agent.id.clone(),
            started: Instant::now(),
            last: Instant::now(),
            durations: StartupPhaseDurations::default(),
        }
    }

    // formal: core — Instant and tracing effects carry the measured duration into the proved named-phase update | rules::record_startup_phase
    pub fn completed(&mut self, phase: &'static str) {
        let now = Instant::now();
        let elapsed_ms = now.duration_since(self.last).as_millis() as u64;
        self.durations = record_startup_phase(self.durations, phase, elapsed_ms);
        tracing::info!(target: "cma::sandbox::agent_worker::startup_timing",
            agent_id = %self.agent_id,
            phase,
            elapsed_ms,
            "Agent startup phase completed"
        );
        self.last = now;
    }

    // formal: core — Sample the elapsed Instant duration and apply the proved completion projection | rules::finish_startup_phases
    pub fn finish(self) -> StartupPhaseDurations {
        finish_startup_phases(self.durations, self.started.elapsed().as_millis())
    }
}
