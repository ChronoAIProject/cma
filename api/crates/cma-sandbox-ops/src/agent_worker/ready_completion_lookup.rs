//! Schedule the bounded admission read from the original Ready publication.

use std::{future::Future, sync::Arc};

use layer2_core::{
    sandbox::{store::AgentCreateAdmission, Agent, Sandbox, SandboxStoreError},
    AgentId,
};
use tokio::sync::Semaphore;
use tokio::time::Instant;

use super::{
    completion_lookup::schedule_completion_event, startup_publication::startup_ready_committed,
    startup_timing::StartupPhaseDurations,
};

// formal: blocked — Schedule durable admission lookup only on the original first Ready publication. | Tokio clocks and semaphore, startup phase registry and Store future | first_ready_completion selects the publication and completion_lookup_result preserves the exact admission read. | completion_lookup::ready_lookup_keeps_the_first_publication_and_semaphore_gates
pub fn schedule_startup_completion<Read>(
    agent: &Agent,
    sandbox: &Sandbox,
    publication_started: Instant,
    slots: &Arc<Semaphore>,
    take_phases: impl FnOnce(&AgentId) -> Option<StartupPhaseDurations>,
    read: impl FnOnce(Agent) -> Read,
) where
    Read: Future<Output = Result<Option<AgentCreateAdmission>, SandboxStoreError>> + Send + 'static,
{
    startup_ready_committed(
        agent,
        sandbox,
        publication_started,
        take_phases,
        |agent, ready, runtime, timing| {
            schedule_completion_event(slots, read, agent, ready, runtime, timing);
        },
    );
}
