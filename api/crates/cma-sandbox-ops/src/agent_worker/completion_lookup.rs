//! Bounded admission enrichment after the Ready publication.

use std::{future::Future, sync::Arc, time::Duration};

use layer2_core::sandbox::{store::AgentCreateAdmission, Agent, SandboxStoreError};
use tokio::sync::Semaphore;

use super::completion_lookup_rules::{
    completion_lookup_result, completion_timing_projection, CompletionAdmission, CompletionLookup,
};
use super::create_completion::{self, CompletionTiming};

const CREATE_COMPLETION_ADMISSION_TIMEOUT: Duration = Duration::from_millis(250);

// formal: blocked — Reserve once, start only an admitted lookup, and emit inside the same permit. | Tokio Semaphore, timeout and tracing | completion_lookup_result, completion_timing_projection | completion_lookup::full_semaphore_emits_without_calling_the_lookup
pub fn schedule_completion_event<Read>(
    slots: &Arc<Semaphore>,
    read: impl FnOnce(Agent) -> Read,
    agent: Agent,
    ready_path: &'static str,
    runtime_path: &'static str,
    timing: CompletionTiming,
) where
    Read: Future<Output = Result<Option<AgentCreateAdmission>, SandboxStoreError>> + Send + 'static,
{
    let permit = match Arc::clone(slots).try_acquire_owned() {
        Ok(permit) => permit,
        Err(_) => {
            tracing::warn!(
                target: "agent_create_completion_lookup",
                parent: None,
                outcome = "admission_lookup_saturated",
                "Agent create completion admission lookup was skipped"
            );
            create_completion::emit(&agent, ready_path, runtime_path, timing);
            return;
        }
    };
    let read = read(agent.clone());
    tokio::spawn(async move {
        let _permit = permit;
        let observed = tokio::time::timeout(CREATE_COMPLETION_ADMISSION_TIMEOUT, read)
            .await
            .map_err(|_| ());
        let admission = match completion_lookup_result(observed) {
            CompletionLookup::Observed(admission) => admission,
            CompletionLookup::StoreFailed => {
                tracing::debug!(
                    target: "agent_create_completion_lookup",
                    parent: None,
                    outcome = "admission_lookup_failed",
                    "Agent create completion admission lookup failed"
                );
                None
            }
            CompletionLookup::TimedOut => {
                tracing::debug!(
                    target: "agent_create_completion_lookup",
                    parent: None,
                    outcome = "admission_lookup_timeout",
                    "Agent create completion admission lookup timed out"
                );
                None
            }
        };
        let (admission_ms, admitted_desktop, admitted_machine_included) =
            completion_timing_projection(admission.map(|value| CompletionAdmission {
                admitted_at_ms: value.admitted_at_ms,
                desktop: value.desktop,
                machine_included: value.machine_included,
            }));
        create_completion::emit(
            &agent,
            ready_path,
            runtime_path,
            CompletionTiming {
                admission_ms,
                admitted_desktop,
                admitted_machine_included,
                ..timing
            },
        );
    });
}
