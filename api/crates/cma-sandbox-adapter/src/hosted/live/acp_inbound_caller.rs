use crate::ingress_budget::diagnostic::text;
pub(super) use cma_runtime_wire::hosted::acp_inbound::permission_id;

use super::acp::{Blocked, Bridge};
use super::acp_correlation::valid_call_with_policy;
use super::update_relay::UpdateRelay;
use crate::{
    ConversationUpdate, SessionUpdate,
};

pub(super) use cma_runtime_wire::hosted::acp_inbound::permission_locator;
use crate::hosted_acp_inbound as inbound;
use crate::hosted_acp_inbound_policy::{
    inbound_scope_activity, locator_refusal_message, orphan_marker_consumed, passive_terminal,
    session_decode_route, session_observation_route, InboundMethod, SessionDecodeRoute,
    SessionObservationRoute,
};
use crate::hosted_subscription_policy::{subscription_delivery, subscription_inputs};
pub(crate) use inbound::outcome_for;

impl Bridge {
    // formal: blocked — Decode the original legacy frame before dispatch. | Serde JSON and asynchronous Bridge | Ignore malformed bytes with no delivery and retain the original decoded value for dispatch. | hosted::live::acp::ingress::tests::malformed_legacy_frame_leaves_no_effect_or_reply
    pub(super) async fn receive(&self, payload: &[u8], updates: &UpdateRelay) -> crate::Result<()> {
        let Ok(frame) = serde_json::from_slice::<serde_json::Value>(payload) else {
            tracing::warn!(bytes = payload.len(), "ACP conversation frame was not JSON");
            return Ok(());
        };

        self.receive_frame(super::retained_json::JsonFrame::legacy(frame), updates)
            .await
    }

    // formal: blocked — Hold the original sign-in, observation, typed and terminal owners through dispatch. | Retained JSON and asynchronous Bridge | Admit effects in the original order before handing the frame to the same dispatch. | hosted::live::acp::output::sign_in_retention_tests::pressure_precedes_cursor_effect_and_acceptance_then_exact_retry_succeeds
    pub(super) async fn receive_frame(
        &self,
        frame: super::retained_json::JsonFrame,
        updates: &UpdateRelay,
    ) -> crate::Result<()> {
        let sign_in = self
            .json_pools
            .as_ref()
            .map(|pools| pools.admit_sign_in(&frame))
            .transpose()?
            .flatten();
        let observation = self
            .json_pools
            .as_ref()
            .map(|pools| pools.admit_observation(&frame))
            .transpose()?
            .flatten();
        let typed = self.prepare_update(&frame, observation.is_some())?;
        let terminal = self.prepare_terminal(&frame)?;
        let frame = frame
            .with_prepared_update(typed.clone())
            .with_prepared_terminal(terminal);
        self.receive_admitted_frame(frame, updates, sign_in, observation, typed)
            .await
    }

    // formal: blocked — Dispatch the original reply or inbound method while preserving prompt ownership. | Tokio waiter map, atomic orphan marker and Serde JSON | Check actual waiter and prompt state before the passive route; consume the orphan marker only on a numeric reply. | hosted::live::acp::tests::reconnect_turn_tests::orphan_terminal_tests::orphan_permission_numeric_result_cannot_emit_an_unscoped_terminal
    pub(super) async fn receive_admitted_frame(
        &self,
        frame: super::retained_json::JsonFrame,
        updates: &UpdateRelay,
        sign_in: Option<super::sign_in_retention::Admission>,
        observation: Option<crate::RuntimeOutputUpdate>,
        typed: Option<super::acp::ingress::PreparedUpdate>,
    ) -> crate::Result<()> {
        if let Some(id) = inbound::response_id(&frame) {
            let waiting = match id.as_str() {
                Some(id) => self.pending.lock().await.remove(id),
                None => None,
            };
            if let Some(waiting) = waiting {
                if waiting.prompt {
                    let terminal = self.terminal_update(&frame)?;
                    if let Some(id) = id.as_str() {
                        self.mark_prompt_completed(id).await;
                    }
                    updates.send(terminal).await;
                }
                let _ = waiting.answer.send(frame);
                return Ok(());
            }
            if let Some(id) = id.as_str() {
                if self.recover_prompt_result(id, &frame, updates).await? {
                    self.orphaned_prompt_response
                        .store(false, std::sync::atomic::Ordering::SeqCst);
                    self.answered.lock().await.clear();
                    return Ok(());
                }
                let already_completed = self.prompt_was_completed(id).await;
                // A passive attachment can deliver an exact durable terminal without a local waiter.
                let valid = (!already_completed).then(|| super::acp::ingress::valid_prompt_id(id));
                let outcome = (valid == Some(true)).then(|| inbound::is_prompt_outcome(&frame));
                if passive_terminal(already_completed, valid, outcome) {
                    let terminal = self.terminal_update(&frame)?;
                    self.mark_prompt_completed(id).await;
                    self.orphaned_prompt_response
                        .store(false, std::sync::atomic::Ordering::SeqCst);
                    updates.send(terminal).await;
                    return Ok(());
                }
            }
            let previous = id.as_i64().map(|_| {
                self.orphaned_prompt_response.swap(false, std::sync::atomic::Ordering::SeqCst)
            });
            if orphan_marker_consumed(previous) {
                // A restored permission has no native terminal identity
                // on this legacy numeric path. Consume the compatibility
                // marker, but never let an unrelated numeric response
                // close whichever turn happens to be active.
                self.answered.lock().await.clear();
            }
            return Ok(());
        }

        match inbound::method(&frame) {
            InboundMethod::Subscription => self.subscription_credential(&frame).await,
            InboundMethod::Update => {
                self.session_update(&frame, updates, observation, typed)
                    .await?
            }
            InboundMethod::Permission => self.blocked_on(&frame, updates).await?,
            InboundMethod::SignIn => self.sign_in(&frame, updates, sign_in).await?,
            InboundMethod::Unknown => {
                if let Some(id) = frame.get("id") {
                    let method = frame.get("method").and_then(serde_json::Value::as_str)
                        .expect("classified unknown method");
                    tracing::info!(%method, "refusing ACP request not offered by this client");
                    self.control_reply(id, || {
                        serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": {
                                "code": -32601,
                                "message": "not offered by this client"
                            },
                        })
                    })
                    .await?;
                }
            }
            InboundMethod::None => {}
        }
        Ok(())
    }

    // formal: blocked — Use the original credential authority and reply route. | Borrowed JSON, subscription provider and asynchronous writer | Validate the actual call ID first, use admitted authority when present and preserve the original legacy success or redacted refusal. | hosted::live::acp::output::correlation_flow_tests::subscription_replies_keep_exact_allowed_ids_and_emit_nothing_for_invalid_ids
    async fn subscription_credential(&self, frame: &serde_json::Value) {
        let Some(id) = frame
            .get("id")
            .filter(|id| valid_call_with_policy(id, self.json_pools.is_some()))
        else {
            return;
        };
        if let Some(policy) = &self.ingress {
            self.subscription_credential_admitted(id, frame.get("params"), policy)
                .await;
            return;
        }
        let binding = self.subscription.as_ref();
        let params = binding.and_then(|_| frame.get("params").filter(|params| params.is_object()));
        let answer = match subscription_inputs(binding, params) {
            Some((binding, params)) => binding.credential(params).await,
            _ => Err(crate::AdapterError::Rejected(text(
                "subscription authority is not bound",
            ))),
        };
        let frame = match subscription_delivery(answer.ok()) {
            Ok(result) => serde_json::json!({"jsonrpc":"2.0", "id":id, "result":result}),
            Err((code, message)) => serde_json::json!({"jsonrpc":"2.0", "id":id, "error":{
                "code":code, "message":message
            }}),
        };
        let _ = self.send(&frame).await;
    }

    // formal: blocked — Deliver an original retained observation or decode only on the checked remaining route. | Serde JSON, retained ownership and asynchronous relay | Read the actual session/update, observe managed context, then keep typed success and diagnostics under their original custody. | hosted::live::acp::ingress::tests::inbound_missing_owner_refuses_before_delivery
    async fn session_update(
        &self,
        frame: &super::retained_json::JsonFrame,
        updates: &UpdateRelay,
        observation: Option<crate::RuntimeOutputUpdate>,
        typed: Option<super::acp::ingress::PreparedUpdate>,
    ) -> crate::Result<()> {
        let Some(session) = frame
            .pointer("/params/sessionId")
            .and_then(serde_json::Value::as_str)
        else {
            tracing::warn!("ACP session update named no conversation");
            return Ok(());
        };
        let Some(value) = frame.pointer("/params/update") else {
            return Ok(());
        };
        self.observe_context_frame_goal(frame).await;
        let observation = match session_observation_route(observation, self.json_pools.is_some()) {
            SessionObservationRoute::Retained(update) => Some(ConversationUpdate::RetainedEffect(update)),
            SessionObservationRoute::InspectLegacy => super::acp_observations::observation(value),
            SessionObservationRoute::Skip => None,
        };
        if let Some(update) = observation {
            self.route_update(session, update, updates).await?;
            return Ok(());
        }
        match session_decode_route(self.ingress.is_some(), typed) {
            SessionDecodeRoute::MissingOwner => {
                return Err(crate::AdapterError::Rejected(text("typed update has no admitted owner")));
            }
            SessionDecodeRoute::Admitted(typed) => {
                match typed {
                    Ok(update) => self.route_update(session, ConversationUpdate::RetainedEffect(update), updates).await?,
                    Err(error) => tracing::debug!(error = %*error, "ACP update is newer than this client understands"),
                }
            }
            SessionDecodeRoute::Legacy(_typed) => {
                match super::runtime_decode::decode::<SessionUpdate>(value, self.json_pools.is_some()) {
                    Ok(update) => self.route_update(session, ConversationUpdate::Said(update), updates).await?,
                    Err(error) => tracing::debug!(%error, "ACP update is newer than this client understands"),
                }
            }
        }
        Ok(())
    }

    // formal: blocked — Deliver the original sign-in notice and reply in order. | Serde JSON, retained notice and asynchronous writer | Decline malformed notices and preserve the original accepted notice owner before replying. | hosted::live::acp::output::sign_in_retention_tests::disabled_policy_keeps_legacy_effect_and_malformed_notice_declines
    async fn sign_in(
        &self,
        frame: &serde_json::Value,
        updates: &UpdateRelay,
        admission: Option<super::sign_in_retention::Admission>,
    ) -> crate::Result<()> {
        let Some(fields) = super::sign_in_retention::Fields::read(frame.get("params")) else {
            tracing::warn!("ACP sign-in request contained no URL");
            if let Some(id) = frame.get("id") {
                self.control_reply(id, || {
                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "action": "decline" },
                    })
                })
                .await?;
            }
            return Ok(());
        };
        let update = fields.owned();
        let update = match admission {
            Some(admission) => admission.wrap(update),
            None => update,
        };
        updates.send(update).await;
        if let Some(id) = frame.get("id") {
            self.control_reply(id, || {
                serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "action": "accept" },
                })
            })
            .await?;
        }
        Ok(())
    }

    // formal: blocked — Reply only to the original invalid scoped request ID. | Borrowed JSON and asynchronous control writer | Preserve the exact invalid-conversation diagnostic and ignore write failure. | hosted::live::acp::output::correlation_flow_tests::retained_permission_ids_preserve_allowed_effects_and_refuse_invalid_ids_without_ack
    pub(super) async fn refuse_invalid_call(&self, frame: &serde_json::Value) {
        if let Some(id) = frame.get("id") {
            let _ = self
                .control_reply(id, || {
                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": "conversation does not match" },
                    })
                })
                .await;
        }
    }
}

// formal: core — Apply the checked original activity ownership result before dropping prompt evidence. | hosted::acp_inbound_policy::inbound_scope_activity
pub(super) fn scope_activity(update: ConversationUpdate, owns_prompt: bool) -> ConversationUpdate {
    let is_activity = matches!(
        update.turn_evidence(),
        Some(crate::TurnEvidence::Activity(_))
    );
    if inbound_scope_activity(is_activity, owns_prompt) {
        update.without_prompt_evidence()
    } else {
        update
    }
}

// formal: blocked — Restore a permission only through its original locator identity, then preserve the exact refusal. | Retained Wire locator and Serde JSON | Return the original call/options and fixed refusal for each restore failure. | hosted::live::acp::ingress::tests::restored_locator_refusals_keep_the_original_diagnostics
pub(super) fn blocked_from_locator(
    id: &str,
    locator: &crate::PermissionLocator,
    session: &str,
) -> crate::Result<Blocked> {
    let restored = inbound::restore_locator(id, locator, session).map_err(|refusal| {
        crate::AdapterError::Rejected(text(locator_refusal_message(refusal)))
    })?;
    Ok(Blocked {
        call: restored.call,
        options: restored.options,
        owns_prompt_waiter: false,
    })
}

#[cfg(test)]
// formal: blocked — Read the original legacy sign-in fields in the fixture. | Serde JSON | Retain userCode before fallback and reject a missing/non-string URL. | hosted::live::sign_in_retention::tests::selected_fields_preserve_legacy_precedence_and_invalid_input
pub(crate) fn sign_in_from(
    params: Option<&serde_json::Value>,
) -> Option<(String, Option<String>, Option<String>)> {
    let text = |key: &str| {
        params
            .and_then(|params| params.get(key))
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    let url = text("url")?;
    Some((
        url,
        text("userCode").or_else(|| text("code")),
        text("message"),
    ))
}
