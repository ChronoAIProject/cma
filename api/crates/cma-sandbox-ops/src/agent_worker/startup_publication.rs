//! Record completion on the first confirmed Ready write.

use std::time::SystemTime;

use layer2_core::{
    sandbox::{Agent, Sandbox},
    AgentId,
};
use tokio::time::Instant;

use super::create_completion::{runtime_path, CompletionTiming};
use super::startup_timing::StartupPhaseDurations;
use crate::operation_rules::scheduler_elapsed_ms;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_publication_spec.rs");

// Rule — The original Agent may emit completion only when it has never recorded a Ready timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_ready_completion_rule(ready, result)))]
pub fn first_ready_completion(ready: Option<&str>) -> bool {
    ready.is_none()
}

// formal: blocked — Sample the original clocks and phases only for the first confirmed publication. | SystemTime, Tokio Instant and phase registry callback | first_ready_completion, scheduler_elapsed_ms | startup_publication::already_ready_does_not_take_phases_or_schedule
pub fn startup_ready_committed(
    agent: &Agent,
    sandbox: &Sandbox,
    publication_started: Instant,
    take_phases: impl FnOnce(&AgentId) -> Option<StartupPhaseDurations>,
    schedule: impl FnOnce(Agent, &'static str, &'static str, CompletionTiming),
) {
    if !first_ready_completion(agent.ready_at.as_deref()) {
        return;
    }
    schedule(
        agent.clone(),
        "ordinary",
        runtime_path(agent, sandbox),
        CompletionTiming {
            admission_ms: None,
            admitted_desktop: None,
            admitted_machine_included: None,
            ready_at: SystemTime::now(),
            publish_ready_ms: scheduler_elapsed_ms(publication_started.elapsed().as_millis()),
            startup_phases: take_phases(&agent.id),
        },
    );
}
