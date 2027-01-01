use crate::ingress_budget::diagnostic::text;
pub(super) use cma_runtime_wire::hosted::acp_inbound::permission_id;

use super::acp::{Blocked, Bridge};
use super::acp_correlation::valid_call_with_policy;
use super::update_relay::UpdateRelay;
use crate::{
    ConversationUpdate, SessionUpdate,
};

pub(super) use cma_runtime_wire::hosted::acp_inbound::permission_locator;
use cma_sandbox_adapter::hosted_acp_inbound as inbound;
use cma_sandbox_adapter::hosted_acp_inbound_policy::{inbound_scope_activity, passive_terminal, InboundMethod};
pub(crate) use inbound::outcome_for;

impl Bridge {
    pub(super) async fn receive(&self, payload: &[u8], updates: &UpdateRelay) -> crate::Result<()> {
        let Ok(frame) = serde_json::from_slice::<serde_json::Value>(payload) else {
            tracing::warn!(bytes = payload.len(), "ACP conversation frame was not JSON");
            return Ok(());
        };

        self.receive_frame(super::retained_json::JsonFrame::legacy(frame), updates)
            .await
    }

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
            if id.as_i64().is_some()
                && self
                    .orphaned_prompt_response
                    .swap(false, std::sync::atomic::Ordering::SeqCst)
            {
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
        let answer = match (&self.subscription, frame.get("params")) {
            (Some(binding), Some(params)) if params.is_object() => binding.credential(params).await,
            _ => Err(crate::AdapterError::Rejected(text(
                "subscription authority is not bound",
            ))),
        };
        let frame = match answer {
            Ok(result) => serde_json::json!({"jsonrpc":"2.0", "id":id, "result":result}),
            Err(_) => serde_json::json!({"jsonrpc":"2.0", "id":id, "error":{
                "code":-32001, "message":"Re-login with Codex subscription to continue"
            }}),
        };
        let _ = self.send(&frame).await;
    }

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
        let observation = match observation {
            Some(update) => Some(ConversationUpdate::RetainedEffect(update)),
            None if self.json_pools.is_none() => super::acp_observations::observation(value),
            None => None,
        };
        if let Some(update) = observation {
            self.route_update(session, update, updates).await?;
            return Ok(());
        }
        if self.ingress.is_some() {
            match typed.ok_or_else(|| {
                crate::AdapterError::Rejected(text("typed update has no admitted owner"))
            })? {
                Ok(update) => {
                    self.route_update(session, ConversationUpdate::RetainedEffect(update), updates)
                        .await?;
                }
                Err(error) => {
                    tracing::debug!(error = %*error, "ACP update is newer than this client understands")
                }
            }
            return Ok(());
        }
        match super::runtime_decode::decode::<SessionUpdate>(value, self.json_pools.is_some()) {
            Ok(update) => {
                self.route_update(session, ConversationUpdate::Said(update), updates)
                    .await?;
            }
            Err(error) => {
                tracing::debug!(%error, "ACP update is newer than this client understands");
            }
        }
        Ok(())
    }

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

pub(super) fn blocked_from_locator(
    id: &str,
    locator: &crate::PermissionLocator,
    session: &str,
) -> crate::Result<Blocked> {
    let restored = inbound::restore_locator(id, locator, session).map_err(|refusal| {
        let reason = match refusal {
            inbound::LocatorRefusal::Request => "permission locator does not belong to this request",
            inbound::LocatorRefusal::Encoding => "permission locator is not readable",
            inbound::LocatorRefusal::Scope => "permission locator belongs to another conversation or version",
        };
        crate::AdapterError::Rejected(text(reason))
    })?;
    Ok(Blocked {
        call: restored.call,
        options: restored.options,
        owns_prompt_waiter: false,
    })
}

#[cfg(test)]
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
