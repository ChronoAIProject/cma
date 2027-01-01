use cma_types::{ids::AgentCommandId, AgentId};

use super::*;
pub use crate::deliverable_receipt::DeliverableTaskSave;
use crate::{
    deliverable_receipt::{
        deliverable_task_identity, deliverable_task_revision, deliverable_task_save_action,
        DeliverableTaskSaveAction, DELIVERABLE_TASK_ATTEMPTS,
    },
    now_rfc3339,
};

pub trait DeliverableTask {
    type Summary: Send;

    fn id(&self) -> &AgentCommandId;
    fn turn_sequence(&self) -> u64;
    fn confirmed(&self, reading: &AnswerDeliverableReading) -> bool;
    fn accept_delivery(&mut self, reading: &AnswerDeliverableReading, verified_at: &str) -> bool;
    fn summary(&self) -> Self::Summary;
}

pub trait DeliverableTaskAgent: Send {
    type Task: DeliverableTask + Send;

    fn task(&mut self) -> Option<&mut Self::Task>;
    fn revision(&self) -> u64;
    fn set_revision(&mut self, revision: u64);
}

#[async_trait::async_trait]
pub trait DeliverableTaskStore: Send + Sync {
    type Agent: DeliverableTaskAgent;

    async fn save_agent(&self, expected_revision: u64, agent: Self::Agent) -> DeliverableTaskSave;
}

type Summary<P> =
    <<<P as DeliverablePorts>::Tasks as DeliverableTaskStore>::Agent as DeliverableTaskAgent>::Task;

impl<P: DeliverablePorts> AnswerDeliverableService<P> {
    // formal: blocked — DeliverableAnswerReads and DeliverableTaskStore::save_agent provide the awaited reads and conditional write. deliverable_task_identity and deliverable_task_revision constrain the write. deliverable_task_save_action selects the bounded retry or final result. | answer_deliverable_service_boundary::answer_deliverable_service_binds_downloads_and_task_writes
    pub async fn confirm_task_delivery(
        &self,
        access: &DeliverableAccess<'_, Context<P>>,
        agent: &AgentId,
        task_id: &AgentCommandId,
        answer: u64,
        delivery: &str,
    ) -> Result<<Summary<P> as DeliverableTask>::Summary, Error<P>> {
        let store = self.task_store.as_ref().ok_or(DeliverableError::NotFound)?;
        self.reads
            .require_owned_final_answer(access.caller, agent, answer)
            .await
            .map_err(DeliverableError::Answer)?;
        let reading = self
            .read_item(access, agent, answer, delivery, true)
            .await?;
        let verified_at = now_rfc3339();
        for attempt in 1..=DELIVERABLE_TASK_ATTEMPTS {
            let mut next = self
                .reads
                .task_agent(access.caller, agent)
                .await
                .map_err(DeliverableError::Answer)?;
            let task = next
                .task()
                .filter(|task| {
                    deliverable_task_identity(
                        task.id().as_str(),
                        task.turn_sequence(),
                        task_id.as_str(),
                        reading.turn_sequence,
                    )
                })
                .ok_or(DeliverableError::NotFound)?;
            if task.confirmed(&reading) {
                return Ok(task.summary());
            }
            if !task.accept_delivery(&reading, &verified_at) {
                return Err(DeliverableError::NotFound);
            }
            let outcome = task.summary();
            let revision = next.revision();
            next.set_revision(
                deliverable_task_revision(revision).ok_or(DeliverableError::Unavailable)?,
            );
            match deliverable_task_save_action(attempt, store.save_agent(revision, next).await) {
                DeliverableTaskSaveAction::ReadBack => {
                    self.reads
                        .check_agent(access.caller, agent)
                        .await
                        .map_err(DeliverableError::Answer)?;
                    return Ok(outcome);
                }
                DeliverableTaskSaveAction::Retry => continue,
                DeliverableTaskSaveAction::Exhausted => return Err(DeliverableError::Unavailable),
                DeliverableTaskSaveAction::NotFound => return Err(DeliverableError::NotFound),
                DeliverableTaskSaveAction::Unavailable => {
                    tracing::warn!("Persisting verified task delivery failed");
                    return Err(DeliverableError::Unavailable);
                }
            }
        }
        Err(DeliverableError::Unavailable)
    }
}
