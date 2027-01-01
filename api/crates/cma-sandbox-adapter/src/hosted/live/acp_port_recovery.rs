use super::Bridge;
use crate::hosted::live::update_relay::UpdateRelay;
use crate::PromptIdentity;

pub(super) struct PromptRecovery(
    crate::acp_recovery::PromptRecovery<
        crate::ConversationUpdate,
        crate::ingress_budget::ReservationBundle,
    >,
);

impl std::ops::Deref for PromptRecovery {
    type Target = crate::acp_recovery::PromptRecovery<
        crate::ConversationUpdate,
        crate::ingress_budget::ReservationBundle,
    >;
    // formal: no decision — Borrow the one stored recovery owner without observing its expected identity.
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for PromptRecovery {
    // formal: no decision — Project the same mutable recovery owner without inspecting its evidence.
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
            crate::acp_recovery::PromptRecovery::new(expected, identities),
        ))
    }
}
impl Bridge {
    // formal: blocked — Recover only the exact retained prompt under the current owner. | Mutex and transport-local pinned identity | Use the original live expected and active prompt, stream presence, requested resume and actual attachment conversation for pinned. Return retained separately from the pin. | hosted::live::acp::tests::backpressure_tests::retained_rejoin_tests::busy_pinned_rejoin_rejects_wrong_stream_revocation_and_unconfirmed_tools
    pub(in super::super) async fn rejoining_prompt(&self, resume: Option<&str>) -> (bool, bool) {
        // Ready has already checked the pinned stream and the current owner.
        let recovery = self.recovery.lock().await;
        let pinned = recovery.expected().is_some_and(|expected| {
            recovery.active_matches(expected.as_str())
                && crate::hosted::live::hosted_control_transport::current_attachment_identity()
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

    // formal: blocked — Remember the dispatched identity in its actual recovery slot. | Tokio recovery mutex and admitted identity owner | Move the original prompt into remember without manufacturing a replacement ID. | hosted::live::acp::tests::reconnect_turn_tests::replacement_bridge_recovers_plain_prompt_result_without_resending
    pub(in super::super) async fn remember_prompt(&self, prompt_id: PromptIdentity) {
        self.recovery.lock().await.remember(prompt_id);
    }

    // formal: blocked — Clear only the matching active prompt after a failed send. | Tokio recovery mutex and original prompt string | Pass the same failed ID to clear_active_if, which delegates equality to active_prompt. | hosted::live::acp::tests::reconnect_turn_tests::retired_prompt_is_proven_unwritten_at_both_writer_guards
    pub(in super::super) async fn clear_active_prompt_if(&self, id: &str) {
        self.recovery.lock().await.clear_active_if(id);
    }

    // formal: blocked — Complete permission ownership for this specific turn before publishing completion. | Distinct permission and recovery locks | Pass the original ID to the optional bounded table and mark_completed. Never clear an unrelated active owner. | hosted::live::acp::tests::permission_tests::prompt_transition_does_not_reuse_an_earlier_turns_approval
    pub(in super::super) async fn mark_prompt_completed(&self, id: &str) {
        if let Some(state) = &self.permission_state {
            state.lock().await.complete_prompt(id);
        }
        self.recovery.lock().await.mark_completed(id);
    }

    // formal: blocked — Check replay evidence against the terminal slot held by this bridge. | Tokio recovery mutex and borrowed RPC identity | Use was_completed on this attachment and exact reply ID, without consuming the active slot. | hosted::live::acp::tests::reconnect_turn_tests::waiterless_prompt_response_keeps_exact_identity_and_is_idempotent
    pub(in super::super) async fn prompt_was_completed(&self, id: &str) -> bool {
        self.recovery.lock().await.was_completed(id)
    }

    // formal: blocked — Bind one retained terminal to the expected prompt. | Retained JSON, waiter table, permission lock and relay | Ignore foreign IDs before decoding. Complete permissions only after decoding and publish only the effect returned by capture. | hosted::live::acp::tests::reconnect_turn_tests::recovered_terminal_waits_for_handshake_and_routes_exact_failure_once
    pub(in super::super) async fn recover_prompt_result(
        &self,
        id: &str,
        frame: &crate::hosted::live::retained_json::JsonFrame,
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

    // formal: blocked — Release a verified recovered terminal at most once. | Recovery lock and asynchronous relay | Consume the original verified slot under the lock. Never send a replacement when it is empty. | hosted::live::acp::tests::reconnect_turn_tests::recovered_terminal_waits_for_handshake_and_routes_exact_failure_once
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
