//! Drive the existing model-budget stop through the held live attachment.

use crate::{
    live_budget_stop_policy::{
        budget_stop_current_input, budget_stop_observation, budget_stop_retained,
        BudgetStopObservation, BudgetStopStamp,
    },
    live_recovery::LiveAgentAttachmentIdentity,
};
use layer2_core::{budget::BudgetStop, sandbox::AgentUpdateRecorder};
use std::{future::Future, sync::Arc, time::Duration};

pub struct BudgetMonitor(tokio::task::AbortHandle);

impl Drop for BudgetMonitor {
    // formal: no decision — Cancel the task owned by this monitor.
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub trait BudgetStopHost: Send + Sync + 'static {
    type Input: Send;

    fn current_input(&self, attachment: &LiveAgentAttachmentIdentity) -> Option<Self::Input>;
    fn send_interrupt(
        &self,
        input: Self::Input,
        attachment: LiveAgentAttachmentIdentity,
        recorder: Arc<dyn AgentUpdateRecorder>,
        stop: BudgetStop,
    ) -> impl Future<Output = bool> + Send;
}

// formal: core — Check the original stop and sender before attempting the guarded runtime write. | live_budget_stop_policy::budget_stop_current_input
pub fn monitor<H: BudgetStopHost>(
    host: H,
    attachment: LiveAgentAttachmentIdentity,
    recorder: Arc<dyn AgentUpdateRecorder>,
) -> BudgetMonitor {
    let task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(1));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            let observed = recorder
                .budget_stop(&attachment.agent_id, attachment.runtime_generation)
                .await;
            let stop = match budget_stop_observation(observed) {
                BudgetStopObservation::Observed(stop) => stop,
                BudgetStopObservation::Retry => continue,
                BudgetStopObservation::Unavailable => {
                    tracing::warn!(target: "cma::sandbox::live_agents::budget", "model budget stop observation is unavailable");
                    continue;
                }
            };
            let Some(input) = budget_stop_current_input(
                attachment.agent_id.as_str(),
                attachment.runtime_generation,
                stop_stamp(&stop),
                || host.current_input(&attachment),
            ) else {
                // Recovery can record output before its command route is published.
                continue;
            };
            // Confirmation is evidence of the send. Terminal evidence still controls settlement.
            if !host
                .send_interrupt(input, attachment.clone(), recorder.clone(), stop)
                .await
            {
                tracing::warn!(target: "cma::sandbox::live_agents::budget", "model budget interruption awaits runtime confirmation");
            }
        }
    });
    BudgetMonitor(task.abort_handle())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetGuardRefusal {
    AttachmentChanged,
    Unavailable,
    StopChanged,
}

// formal: core — Preserve the attachment-before-reread order and require the original complete stop. | live_budget_stop_policy::budget_stop_retained
pub async fn check_interrupt(
    attachment: &LiveAgentAttachmentIdentity,
    recorder: &dyn AgentUpdateRecorder,
    expected: &BudgetStop,
    current_input: impl FnOnce() -> bool + Send,
) -> Result<(), BudgetGuardRefusal> {
    let expected = stop_stamp(expected);
    if budget_stop_current_input(
        attachment.agent_id.as_str(),
        attachment.runtime_generation,
        expected,
        || current_input().then_some(()),
    )
    .is_none()
    {
        return Err(BudgetGuardRefusal::AttachmentChanged);
    }
    let observed = recorder
        .budget_stop(&attachment.agent_id, attachment.runtime_generation)
        .await
        .map_err(|_| BudgetGuardRefusal::Unavailable)?;
    if budget_stop_retained(expected, observed.as_ref().map(stop_stamp)) {
        Ok(())
    } else {
        Err(BudgetGuardRefusal::StopChanged)
    }
}

// formal: no decision — Borrow the exact stop identifiers and fieldless reason discriminant.
fn stop_stamp(stop: &BudgetStop) -> BudgetStopStamp<'_> {
    BudgetStopStamp {
        agent: stop.agent_id.as_str(),
        generation: stop.runtime_generation,
        turn: stop.turn_sequence,
        reason: stop.reason as isize,
    }
}
