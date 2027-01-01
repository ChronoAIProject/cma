use crate::hosted_acp_settings_support::{
    cached_instruction_support, instruction_support_after_probe, InstructionSupportObservation,
};

use super::{AdapterError, Bridge, SettingsRequest, CALL_DEADLINE};

#[async_trait::async_trait]
impl crate::ConversationSettingsSupport for Bridge {
    // formal: no decision — Borrow the original input guard from the existing subscription when present.
    fn input_readiness(&self) -> Option<&dyn crate::ConversationInputGuard> {
        self.subscription.as_ref()?.input_readiness()
    }

    // formal: no decision — Read the permission held by this attachment.
    async fn attach_permission_open(&self) -> bool {
        self.deferred_attach_permission().await.is_some()
    }

    // formal: blocked — Expose the original progress and history watches with their owners. | Tokio watch and retained custody | Take the actual output observation and attach the original history observation. | hosted::live::acp::ingress::watch_tests::observers_outlive_the_bridge_without_releasing_watch_storage
    async fn delivery_observation(&self) -> crate::ingress_budget::DeliveryObservation {
        crate::ingress_budget::DeliveryObservation::from_watches(
            self.output_observation().await,
            Some(self.retained_history_deadline.observe()),
        )
    }
    // formal: blocked — Observe whether the original context reports a readiness session. | Async retained session and context custody | Apply the original readiness check before reporting the presence of a session. | hosted::live::acp::tests::transport_refresh_tests::transport_readiness_requires_exact_stable_absence_and_retains_native_goal_veto
    async fn managed_context_may_be_ready(&self) -> bool {
        self.context_readiness_session().await.is_some()
    }
    // formal: blocked — Borrow the original legacy deadline receiver. | Tokio watch | Hold the actual history watch and expose a receiver only from its legacy route. | hosted::live::acp::ingress::watch_tests::observers_outlive_the_bridge_without_releasing_watch_storage
    async fn retained_history_deadline(
        &self,
    ) -> Option<tokio::sync::watch::Receiver<Option<tokio::time::Instant>>> {
        self.retained_history_deadline.legacy_receiver()
    }
    // formal: blocked — Expose the original legacy progress receiver. | Tokio watch and retained delivery | Observe the same output and preserve the admitted ownership boundary. | hosted::live::acp::ingress::watch_tests::observers_outlive_the_bridge_without_releasing_watch_storage
    async fn managed_context_progress(&self) -> Option<tokio::sync::watch::Receiver<u64>> {
        self.output_progress().await
    }

    // formal: blocked — Read the original managed context receipt route. | Async runtime status and retained context | Request the same sequence with the ordinary context intent. | hosted::live::acp::tests::transport_refresh_tests::transport_readiness_requires_exact_stable_absence_and_retains_native_goal_veto
    async fn managed_context_receipt(&self, sequence: u64) -> Option<String> {
        self.context_readiness_receipt(sequence, false).await
    }

    // formal: blocked — Read the original managed transport receipt route. | Async runtime status and native goal check | Request the same sequence with the transport intent and its original additional checks. | hosted::live::acp::tests::transport_refresh_tests::transport_readiness_requires_exact_stable_absence_and_retains_native_goal_veto
    async fn managed_transport_receipt(&self, sequence: u64) -> Option<String> {
        self.context_readiness_receipt(sequence, true).await
    }

    // formal: blocked — Forward the original support probe without changing its cache. | Atomic cache and async ACP exchange | Preserve the original returned support decision and wire observation. | hosted::live::acp::tests::settings_tests::legacy_instruction_probe_caches_only_the_original_support_evidence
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
