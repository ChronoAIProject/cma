use super::Bridge;
use crate::hosted::update_relay::UpdateRelay;
use crate::PromptIdentity;

/// Only the exact durable active prompt can recover across an API attachment.
/// Its result may be in the runtime backlog before initialize answers; release
/// it only once the complete handshake verifies the retained conversation.
pub(super) struct PromptRecovery {
    expected: Option<PromptIdentity>,
    /// Prompt identity admitted by this attachment. Keep it after the local
    /// waiter disappears so a late response remains turn-scoped.
    active: Option<PromptIdentity>,
    /// Terminal identity already emitted by this attachment. Duplicate
    /// responses are harmless replays and must not create another terminal.
    completed: Option<PromptIdentity>,
    verified: bool,
    /// A terminal observed before handshake verification, paired with the
    /// exact native identity carried by that response. `completed` tracks the
    /// latest observed terminal for duplicate suppression, so it must never be
    /// consulted to label this pending result.
    outcome: Option<crate::ConversationUpdate>,
    _identities: Option<crate::ingress_budget::ReservationBundle>,
}

impl PromptRecovery {
    pub(super) fn new(
        expected: Option<PromptIdentity>,
        policy: Option<&crate::ingress_budget::IngressOwnershipPolicy>,
    ) -> crate::Result<Self> {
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
        Ok(Self {
            active: expected.clone(),
            expected,
            completed: None,
            verified: false,
            outcome: None,
            _identities: identities,
        })
    }

    pub(super) fn remember(&mut self, prompt_id: PromptIdentity) {
        self.active = Some(prompt_id);
    }

    fn active_matches(&self, id: &str) -> bool {
        self.active
            .as_ref()
            .is_some_and(|prompt_id| prompt_id.as_str() == id)
    }

    pub(super) fn clear_active_if(&mut self, id: &str) {
        if self.active_matches(id) {
            self.active = None;
        }
    }

    pub(super) fn mark_completed(&mut self, id: &str) {
        if let Some(prompt_id) = PromptIdentity::parse(id) {
            self.clear_active_if(id);
            self.completed = Some(prompt_id);
        }
    }

    pub(super) fn was_completed(&self, id: &str) -> bool {
        self.completed
            .as_ref()
            .is_some_and(|prompt_id| prompt_id.as_str() == id)
    }
}

impl Bridge {
    pub(in super::super) async fn rejoining_prompt(&self, resume: Option<&str>) -> (bool, bool) {
        // Ready has already checked the pinned stream and the current owner.
        let recovery = self.recovery.lock().await;
        let pinned = recovery
            .expected
            .as_ref()
            .is_some_and(|expected| recovery.active_matches(expected.as_str()))
            && crate::hosted::hosted_control_transport::current_attachment_identity().is_some_and(
                |identity| {
                    identity.stream_id.is_some()
                        && resume == Some(identity.conversation_id.0.as_ref())
                },
            );
        (
            recovery.expected.is_some() || recovery.outcome.is_some(),
            pinned,
        )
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
        if recovery.expected.as_ref().map(PromptIdentity::as_str) != Some(id) {
            return Ok(false);
        }
        let outcome = self.terminal_update(frame)?;
        if let Some(state) = &self.permission_state {
            state.lock().await.complete_prompt(id);
        }
        recovery.mark_completed(id);
        recovery.expected = None;
        if recovery.verified {
            updates.send(outcome).await;
        } else {
            recovery.outcome = Some(outcome);
        }
        Ok(true)
    }

    pub(super) async fn release_recovered_prompt(&self, updates: &UpdateRelay) {
        let mut recovery = self.recovery.lock().await;
        recovery.verified = true;
        if let Some(outcome) = recovery.outcome.take() {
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
        assert_eq!(recovery.expected.as_ref(), Some(&current));
    }
    recovery.mark_completed(current.as_str());
    assert!(!recovery.active_matches(current.as_str()));
}
