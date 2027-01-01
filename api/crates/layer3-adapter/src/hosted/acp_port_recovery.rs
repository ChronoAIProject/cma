use super::Bridge;
use crate::hosted::update_relay::UpdateRelay;
use crate::PromptIdentity;

pub(super) struct PromptRecovery(
    cma_sandbox_adapter::acp_recovery::PromptRecovery<
        crate::ConversationUpdate,
        crate::ingress_budget::ReservationBundle,
    >,
);

impl std::ops::Deref for PromptRecovery {
    type Target = cma_sandbox_adapter::acp_recovery::PromptRecovery<
        crate::ConversationUpdate,
        crate::ingress_budget::ReservationBundle,
    >;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for PromptRecovery {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl PromptRecovery {
    // formal: blocked — Acquire all native identity reservations ahead of cloning. | Ingress quota | The reservation is held by the lower recovery owner until all its slots drop. | only_the_recovered_prompt_can_clear_its_active_identity
    pub(super) fn new(
        expected: Option<PromptIdentity>,
        policy: Option<&crate::ingress_budget::IngressOwnershipPolicy>,
    ) -> crate::Result<PromptRecovery> {
        // Native prompt identities contain a 13-byte prefix and 64 hex digits.
        // Three retained slots plus an incoming replacement can coexist.
        let identities = policy
            .map(|policy| {
                policy.reserve(
                    crate::ingress_budget::IngressClass::Data,
                    crate::ingress_budget::AllocationPlan::new(
                        "prompt recovery identities",
                        &[4 * 77],
                    )?,
                )
            })
            .transpose()?;
        Ok(Self(
            cma_sandbox_adapter::acp_recovery::PromptRecovery::new(expected, identities),
        ))
    }
}
impl Bridge {
    pub(in super::super) async fn rejoining_prompt(&self, resume: Option<&str>) -> (bool, bool) {
        // Ready has already checked the pinned stream and the current owner.
        let recovery = self.recovery.lock().await;
        let pinned = recovery.expected().is_some_and(|expected| {
            recovery.active_matches(expected.as_str())
                && crate::hosted::hosted_control_transport::current_attachment_identity()
                    .is_some_and(|identity| {
                        recovery.pinned(
                            identity.stream_id.is_some(),
                            resume,
                            identity.conversation_id.0.as_ref(),
                        )
                    })
        });
        (recovery.retained(), pinned)
    }

    pub(in super::super) async fn remember_prompt(&self, prompt_id: PromptIdentity) {
        self.recovery.lock().await.remember(prompt_id);
    }

    pub(in super::super) async fn clear_active_prompt_if(&self, id: &str) {
        self.recovery.lock().await.clear_active_if(id);
    }

    pub(in super::super) async fn mark_prompt_completed(&self, id: &str) {
        if let Some(state) = &self.permission_state {
            state.lock().await.complete_prompt(id);
        }
        self.recovery.lock().await.mark_completed(id);
    }

    pub(in super::super) async fn prompt_was_completed(&self, id: &str) -> bool {
        self.recovery.lock().await.was_completed(id)
    }

    pub(in super::super) async fn recover_prompt_result(
        &self,
        id: &str,
        frame: &crate::hosted::retained_json::JsonFrame,
        updates: &UpdateRelay,
    ) -> crate::Result<bool> {
        let mut recovery = self.recovery.lock().await;
        if !recovery.expects(id) {
            return Ok(false);
        }
        let outcome = self.terminal_update(frame)?;
        if let Some(state) = &self.permission_state {
            state.lock().await.complete_prompt(id);
        }
        if let Some(outcome) = recovery.capture(id, outcome) {
            updates.send(outcome).await;
        }
        Ok(true)
    }

    pub(super) async fn release_recovered_prompt(&self, updates: &UpdateRelay) {
        let mut recovery = self.recovery.lock().await;
        if let Some(outcome) = recovery.verified() {
            updates.send(outcome).await;
        }
    }
}

#[test]
fn only_the_recovered_prompt_can_clear_its_active_identity() {
    let current = PromptIdentity::new("retained", 19, 158);
    let mut recovery = PromptRecovery::new(Some(current.clone()), None).unwrap();
    for earlier in [
        PromptIdentity::new("retained", 19, 157),
        PromptIdentity::new("retained", 18, 158),
        PromptIdentity::new("other", 19, 158),
    ] {
        recovery.mark_completed(earlier.as_str());
        assert!(recovery.was_completed(earlier.as_str()));
        assert!(recovery.active_matches(current.as_str()));
        assert_eq!(recovery.expected(), Some(&current));
    }
    recovery.mark_completed(current.as_str());
    assert!(!recovery.active_matches(current.as_str()));
}
