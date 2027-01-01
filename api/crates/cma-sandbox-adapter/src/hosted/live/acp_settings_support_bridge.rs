use crate::hosted_acp_settings_support::{
    cached_instruction_support, instruction_support_after_probe, InstructionSupportObservation,
};

use super::{AdapterError, Bridge, SettingsRequest, CALL_DEADLINE};

#[async_trait::async_trait]
impl crate::ConversationSettingsSupport for Bridge {
    fn input_readiness(&self) -> Option<&dyn crate::ConversationInputGuard> {
        self.subscription.as_ref()?.input_readiness()
    }

    // formal: no decision — Read the permission held by this attachment.
    async fn attach_permission_open(&self) -> bool {
        self.deferred_attach_permission().await.is_some()
    }

    async fn delivery_observation(&self) -> crate::ingress_budget::DeliveryObservation {
        crate::ingress_budget::DeliveryObservation::from_watches(
            self.output_observation().await,
            Some(self.retained_history_deadline.observe()),
        )
    }
    async fn managed_context_may_be_ready(&self) -> bool {
        self.context_readiness_session().await.is_some()
    }
    async fn retained_history_deadline(
        &self,
    ) -> Option<tokio::sync::watch::Receiver<Option<tokio::time::Instant>>> {
        self.retained_history_deadline.legacy_receiver()
    }
    async fn managed_context_progress(&self) -> Option<tokio::sync::watch::Receiver<u64>> {
        self.output_progress().await
    }

    async fn managed_context_receipt(&self, sequence: u64) -> Option<String> {
        self.context_readiness_receipt(sequence, false).await
    }

    async fn managed_transport_receipt(&self, sequence: u64) -> Option<String> {
        self.context_readiness_receipt(sequence, true).await
    }

    async fn system_prompt_supported(&self) -> bool {
        self.instructions_supported().await
    }
}

impl Bridge {
    // formal: blocked — Read the existing instruction support cache and probe the original runtime when unknown. | AtomicU8, Tokio timeout and ACP response | Use the checked cache and actual support reply before publishing the original cache byte. | hosted::live::acp::tests::settings_tests::legacy_instruction_probe_caches_only_the_original_support_evidence
    pub(in crate::hosted::live) async fn instructions_supported(&self) -> bool {
        use std::sync::atomic::Ordering;
        if let Some(supported) =
            cached_instruction_support(self.instructions_support.load(Ordering::Acquire))
        {
            return supported;
        }
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            self.call_prepared(
                "cma/agent-instructions",
                &SettingsRequest::Support { action: "support" },
                CALL_DEADLINE,
            ),
        )
        .await;
        let observation = match &result {
            Ok(Ok(value)) => InstructionSupportObservation::Reply {
                supported: value.get("supported").and_then(serde_json::Value::as_bool),
                version: value.get("version").and_then(serde_json::Value::as_u64),
            },
            Ok(Err(AdapterError::Rejected(_))) => InstructionSupportObservation::Rejected,
            _ => InstructionSupportObservation::Unavailable,
        };
        let (supported, cache) = instruction_support_after_probe(observation);
        if let Some(value) = cache {
            self.instructions_support.store(value, Ordering::Release);
        }
        supported
    }
}
