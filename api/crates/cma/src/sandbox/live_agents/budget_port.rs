use cma_conversation_service::{
    live_budget_stop::{self, BudgetGuardRefusal, BudgetStopHost},
};
use layer2_core::{budget::BudgetStop, sandbox::AgentUpdateRecorder};
use layer3_adapter::{
    AdapterError, ConversationInput, ConversationInputGuard, ConversationInputSender,
};
use std::sync::{Arc, Weak};

use super::{LiveAgentAttachmentIdentity, LiveAgentRegistry};

pub(super) use live_budget_stop::BudgetMonitor;

struct RegistryBudgetStop(Weak<LiveAgentRegistry>);

pub(super) fn monitor(
    registry: Weak<LiveAgentRegistry>,
    attachment: LiveAgentAttachmentIdentity,
    recorder: Arc<dyn AgentUpdateRecorder>,
) -> BudgetMonitor {
    live_budget_stop::monitor(RegistryBudgetStop(registry), attachment, recorder)
}

impl BudgetStopHost for RegistryBudgetStop {
    type Input = ConversationInputSender;

    fn current_input(&self, attachment: &LiveAgentAttachmentIdentity) -> Option<Self::Input> {
        current_input(&self.0, attachment)
    }

    async fn send_interrupt(
        &self,
        input: ConversationInputSender,
        attachment: LiveAgentAttachmentIdentity,
        recorder: Arc<dyn AgentUpdateRecorder>,
        stop: BudgetStop,
    ) -> bool {
        let guard = Arc::new(BudgetInterruptGuard {
            registry: self.0.clone(),
            attachment,
            recorder,
            stop,
        });
        matches!(
            input.send_guarded(ConversationInput::Cancel, guard).await,
            layer3_adapter::ConversationSendOutcome::WriteConfirmed
        )
    }
}

fn current_input(
    registry: &Weak<LiveAgentRegistry>,
    attachment: &LiveAgentAttachmentIdentity,
) -> Option<ConversationInputSender> {
    registry.upgrade()?.published_input(attachment)
}

struct BudgetInterruptGuard {
    registry: Weak<LiveAgentRegistry>,
    attachment: LiveAgentAttachmentIdentity,
    recorder: Arc<dyn AgentUpdateRecorder>,
    stop: BudgetStop,
}

#[async_trait::async_trait]
impl ConversationInputGuard for BudgetInterruptGuard {
    async fn check(&self) -> layer3_adapter::Result<()> {
        live_budget_stop::check_interrupt(
            &self.attachment,
            self.recorder.as_ref(),
            &self.stop,
            || current_input(&self.registry, &self.attachment).is_some(),
        )
        .await
        .map_err(|refusal| match refusal {
            BudgetGuardRefusal::AttachmentChanged => {
                AdapterError::Rejected("budget stop attachment changed".into())
            }
            BudgetGuardRefusal::Unavailable => {
                AdapterError::InputAuthorityUnavailable("budget stop is unavailable".into())
            }
            BudgetGuardRefusal::StopChanged => {
                AdapterError::Rejected("budget stop turn changed".into())
            }
        })
    }
}

#[cfg(test)]
#[path = "budget_tests.rs"]
mod tests;
