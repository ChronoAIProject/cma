//! Native recorder effects and the existing CMA fixture namespace.

use crate::telemetry::agent_output::terminal::{conversation_result, TerminalObservation};
use cma_conversation_service::live_budget_stop::BudgetMonitor;
use cma_conversation_service::live_output_recorder::{self, OutputObservation, OutputRecorderHost};
use layer2_core::sandbox::{AgentConversationError, AgentUpdateOutcome, AgentUpdateRecorder};
use layer3_adapter::{terminal_observation::{Outcome, Stage}, ConversationUpdate};
use std::future::Future;
use std::sync::{Arc, Weak};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio::time::Instant;

use super::{CmaRegistryHost, LiveAgentAttachmentIdentity, LiveAgentRegistry, LiveAgentTarget};

#[cfg(test)]
use layer2_core::{sandbox::AgentMessageAssembly, AgentId};
#[cfg(test)]
use layer3_adapter::RuntimeOutputReceipt;
#[cfg(test)]
use std::time::Duration;

#[cfg(test)]
#[path = "updates_coalesce_tests.rs"]
mod coalesce_tests;
#[cfg(test)]
#[path = "updates_replay_tests.rs"]
mod replay_tests;
#[cfg(test)]
#[path = "updates_terminal_tests.rs"]
mod terminal_tests;
#[cfg(test)]
#[path = "updates_tests.rs"]
mod tests;

impl OutputRecorderHost for CmaRegistryHost {
    type Observation = TerminalObservation;

    fn monitor_budget(
        registry: Weak<LiveAgentRegistry>,
        attachment: LiveAgentAttachmentIdentity,
        recorder: Arc<dyn AgentUpdateRecorder>,
    ) -> BudgetMonitor {
        super::budget::monitor(registry, attachment, recorder)
    }

    fn observe_output<T: Send>(
        future: impl Future<Output = Result<T, AgentConversationError>> + Send,
    ) -> impl Future<Output = Result<T, AgentConversationError>> + Send {
        crate::telemetry::agent_output::observe(future)
    }
}

impl OutputObservation for TerminalObservation {
    fn dequeue(update: &ConversationUpdate) -> Option<Self> {
        Self::dequeue(update)
    }

    fn prefix_flush_started(&self) -> Instant {
        self.phase(Stage::PrefixFlushStarted, Outcome::Pending, None);
        Instant::now()
    }

    fn prefix_flush_finished(&self, result: &Result<(), AgentConversationError>, started: Instant) {
        let outcome = result.as_ref().err().map_or(Outcome::Ok, conversation_result);
        self.phase(Stage::PrefixFlushFinished, outcome, Some(started));
    }

    fn terminal_record_started(&self) {
        self.phase(Stage::TerminalRecordStarted, Outcome::Pending, None);
    }

    fn record<T: Send>(
        &mut self,
        future: impl Future<Output = T> + Send,
    ) -> impl Future<Output = T> + Send {
        Self::record(self, future)
    }

    fn retry(&mut self) {
        Self::retry(self);
    }

    fn finish(&self, outcome: Option<&AgentUpdateOutcome>, error: Option<&AgentConversationError>) {
        Self::finish(self, outcome, error);
    }
}

pub(crate) fn spawn_update_task(
    registry: Weak<LiveAgentRegistry>,
    activated: oneshot::Receiver<LiveAgentAttachmentIdentity>,
    updates: mpsc::Receiver<ConversationUpdate>,
    recorder: Arc<dyn AgentUpdateRecorder>,
) -> AbortHandle {
    live_output_recorder::spawn_update_task(registry, activated, updates, recorder)
}

#[cfg(test)]
pub(super) fn spawn_observed(
    registry: Weak<LiveAgentRegistry>,
    activated: oneshot::Receiver<LiveAgentAttachmentIdentity>,
    updates: mpsc::Receiver<ConversationUpdate>,
    recorder: Arc<dyn AgentUpdateRecorder>,
) -> (AbortHandle, oneshot::Receiver<()>) {
    live_output_recorder::spawn_observed(registry, activated, updates, recorder)
}

pub(in crate::sandbox) struct RetainedOutput<'a> {
    pub updates: &'a mut mpsc::Receiver<ConversationUpdate>,
    pub stream: &'a mut Option<uuid::Uuid>,
}

impl RetainedOutput<'_> {
    pub(in crate::sandbox) async fn while_opening<T>(
        self,
        opening: impl Future<Output = layer3_adapter::Result<T>>,
        recorder: &dyn AgentUpdateRecorder,
        target: &LiveAgentTarget,
    ) -> layer3_adapter::Result<T> {
        live_output_recorder::RetainedOutput { updates: self.updates, stream: self.stream }
            .while_opening::<T, CmaRegistryHost>(opening, recorder, target)
            .await
    }
}

#[cfg(test)]
use live_output_recorder::acknowledge;

#[cfg(test)]
async fn record_received(
    recorder: &dyn AgentUpdateRecorder,
    agent_id: &AgentId,
    generation: u64,
    assembly: &mut AgentMessageAssembly,
    update: ConversationUpdate,
    pending: &mut Option<RuntimeOutputReceipt>,
) -> Result<(), AgentConversationError> {
    live_output_recorder::record_received::<CmaRegistryHost>(
        recorder, agent_id, generation, assembly, update, pending,
    ).await
}

#[cfg(test)]
async fn process_update(
    recorder: &dyn AgentUpdateRecorder,
    agent_id: &AgentId,
    generation: u64,
    assembly: &mut AgentMessageAssembly,
    update: ConversationUpdate,
    pending: &mut Option<RuntimeOutputReceipt>,
    observation: Option<TerminalObservation>,
) -> Result<(), AgentConversationError> {
    live_output_recorder::process_update::<CmaRegistryHost>(
        recorder, agent_id, generation, assembly, update, pending, observation,
    ).await
}

#[cfg(test)]
async fn flush_output(
    recorder: &dyn AgentUpdateRecorder,
    agent_id: &AgentId,
    generation: u64,
    assembly: &mut AgentMessageAssembly,
    pending: &mut Option<RuntimeOutputReceipt>,
) -> Result<(), AgentConversationError> {
    live_output_recorder::flush_output::<CmaRegistryHost>(
        recorder, agent_id, generation, assembly, pending,
    ).await
}

#[cfg(test)]
pub(crate) async fn record_update(
    recorder: &dyn AgentUpdateRecorder,
    agent_id: &AgentId,
    generation: u64,
    assembly: &mut AgentMessageAssembly,
    update: ConversationUpdate,
) -> Result<(), AgentConversationError> {
    process_update(recorder, agent_id, generation, assembly, update, &mut None, None).await
}
