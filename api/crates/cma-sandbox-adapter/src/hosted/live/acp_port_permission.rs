use crate::ingress_budget::diagnostic::text;
use crate::acp_evidence as rules;
use std::sync::atomic::Ordering;

use super::acp::{Blocked, Bridge};
use super::acp_inbound::{blocked_from_locator, permission_id, permission_locator};
use super::update_relay::UpdateRelay;
use crate::{ConversationUpdate, PermissionDecision, PermissionLocator, PermissionRequest};

impl Bridge {
    // formal: blocked — Decode only a correlated permission request inside its admitted layout. | Serde JSON, typed decode and quota custody | Validate correlation before retaining a permission update. Keep the request, locator and diagnostic in their original storage. | hosted::live::acp::ingress::permission_tests::malformed_permission_decodes_under_admission_without_creating_an_approval
    pub(super) fn prepare_permission(
        &self,
        frame: &serde_json::Value,
        policy: &crate::ingress_budget::IngressOwnershipPolicy,
    ) -> crate::Result<Option<super::acp::ingress::PreparedUpdate>> {
        let Some(params) = frame.get("params") else {
            return Ok(None);
        };
        let Some(call) = frame
            .get("id")
            .filter(|call| super::acp_correlation::valid_call_with_policy(call, true))
        else {
            return Ok(None);
        };
        let crate::acp_permission::Layout {
            retained,
            temporary,
        } = crate::acp_permission::layout(params).ok_or_else(permission_layout)?;
        // Typed decoding finishes before locator serialization starts. Its
        // retained request has a separate allowance throughout both phases.
        let admission = super::acp::ingress::typed::TypedAdmission::with_alternative_work::<
            ConversationUpdate,
        >(params, policy, retained, temporary)?;
        let result = admission
            .initialize(|| {
                let request: crate::RequestPermissionRequest =
                    super::runtime_decode::decode(params, true)?;
                let locator = permission_locator(&request.session_id.0, call, &request.options);
                let id = permission_id(&locator);
                Ok::<_, super::runtime_decode::Error>(ConversationUpdate::Asked(
                    PermissionRequest {
                        id,
                        locator: Some(locator),
                        request,
                    },
                ))
            })
            .transpose();
        Ok(Some(match result {
            Ok(update) => Ok(crate::RuntimeOutputUpdate::from_admitted(
                update.into_shared()?,
            )),
            Err(error) => Err(error.into_shared()?),
        }))
    }

    // formal: blocked — Send a prepared permission request only for the active session. | Permission table, reply frame and async relay | Validate the prepared type and scope. Retain one slot, replay any existing answer and publish an approval only for an unanswered request. | hosted::live::acp::tests::permission_tests::uncertainty::delivered_answer_with_failed_flush_keeps_original_decision
    async fn admitted_permission(
        &self,
        frame: &super::retained_json::JsonFrame,
        updates: &UpdateRelay,
    ) -> crate::Result<()> {
        let Some(prepared) = frame.prepared_update() else {
            return Ok(());
        };
        let update = match prepared {
            Ok(update) => update,
            Err(_) => {
                tracing::warn!("ACP permission request has an unreadable shape");
                return Ok(());
            }
        };
        let ConversationUpdate::Asked(permission) = &*update else {
            return Err(permission_layout());
        };
        let session = permission.request.session_id.0.as_ref();
        if !self.matches_session(session).await {
            self.refuse_invalid_call(frame).await;
            return Ok(());
        }
        let call = frame.get("id").ok_or_else(permission_layout)?;
        let state = self
            .permission_state
            .as_ref()
            .ok_or_else(permission_layout)?;
        let entry = state.lock().await.remember(
            &permission.id,
            call,
            &permission.request.options,
            self.owned_prompt_waiters.load(Ordering::SeqCst) > 0,
        );
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                self.refuse_permission_capacity(call).await;
                return Err(error);
            }
        };
        if self.replay_permission(&entry).await? {
            return Ok(());
        }
        self.route_update(
            session,
            ConversationUpdate::RetainedEffect(update.clone()),
            updates,
        )
        .await?;
        Ok(())
    }

    // formal: blocked — Keep admitted and legacy permission routing under their original owners. | Serde JSON, session lock, permission table and async relay | Preserve admitted dispatch. In legacy mode validate session and correlation before publishing or replaying. | hosted::live::acp::tests::fresh_bridge_tests::fresh_bridge_routes_startup_prompt_permission_cancel_and_gap_frames
    pub(super) async fn blocked_on(
        &self,
        frame: &super::retained_json::JsonFrame,
        updates: &UpdateRelay,
    ) -> crate::Result<()> {
        if self.ingress.is_some() {
            return self.admitted_permission(frame, updates).await;
        }
        let Some(params) = frame.get("params") else {
            return Ok(());
        };
        let Ok(request) = super::runtime_decode::decode::<crate::RequestPermissionRequest>(
            params,
            self.json_pools.is_some(),
        ) else {
            tracing::warn!("ACP permission request has an unreadable shape");
            return Ok(());
        };
        let session = request.session_id.0.to_string();
        if self.session().await.as_deref() != Ok(session.as_str()) {
            tracing::warn!("discarding permission request for another conversation");
            self.refuse_invalid_call(frame).await;
            return Ok(());
        }
        let Some(call) = super::acp_correlation::permission_call(frame, self.json_pools.is_some())
        else {
            tracing::warn!("ACP permission request has an invalid correlation id");
            return Ok(());
        };
        if self.permission_state.is_some() {
            if let Err(error) = super::permission_state::validate(&request.options) {
                self.refuse_permission_capacity(&call).await;
                return Err(error);
            }
        }
        let locator = permission_locator(&session, &call, &request.options);
        let id = permission_id(&locator);
        let owns_prompt_waiter = self.owned_prompt_waiters.load(Ordering::SeqCst) > 0;
        if let Some(state) = &self.permission_state {
            let entry =
                state
                    .lock()
                    .await
                    .remember(&id, &call, &request.options, owns_prompt_waiter);
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    self.refuse_permission_capacity(&call).await;
                    return Err(error);
                }
            };
            if let Some(answer) = entry.answer() {
                self.send(&answer).await?;
                return Ok(());
            }
        } else {
            if let Some(answer) = self.answered.lock().await.get(&id).cloned() {
                let _ = self.send(&answer).await;
                return Ok(());
            }
            self.blocked.lock().await.insert(
                id.clone(),
                Blocked {
                    call,
                    options: request.options.clone(),
                    owns_prompt_waiter,
                },
            );
        }
        self.route_update(
            &session,
            ConversationUpdate::Asked(PermissionRequest {
                id,
                locator: Some(locator),
                request,
            }),
            updates,
        )
        .await?;
        Ok(())
    }

    // formal: blocked — Use the control budget and fixed deadline for capacity refusal. | Ingress quota, Tokio timeout and socket send | Reserve before creating the reply, keep its storage through the bounded send, and leave receipt and effects absent. | hosted::live::acp::tests::permission_tests::uncertainty::blocked_sink_cannot_hold_permission_refusal_past_its_deadline
    async fn refuse_permission_capacity(&self, call: &serde_json::Value) {
        let storage = match &self.ingress {
            Some(policy) => match super::permission_state::reply_plan()
                .and_then(|plan| policy.reserve(crate::ingress_budget::IngressClass::Control, plan))
            {
                Ok(storage) => Some(storage),
                Err(_) => {
                    tracing::warn!("permission refusal could not admit control storage");
                    return;
                }
            },
            None => None,
        };
        let frame = serde_json::json!({
            "jsonrpc":"2.0", "id":call, "error":{
                "code":-32002, "message":"runtime permission retention refused"
            }
        });
        // A peer that does not read cannot keep policy refusal waiting on the
        // sink. Timeout still propagates the original refusal without a receipt.
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            self.send_control_frame(&frame),
        )
        .await;
        drop(frame);
        drop(storage);
    }

    // formal: blocked — Replay a stored answer on its original transport path. | Scoped response storage and socket write | Return false without an answer. Otherwise send the existing answer under the original admitted or legacy budget. | hosted::live::acp::tests::permission_tests::uncertainty::delivered_answer_with_failed_flush_keeps_original_decision
    async fn replay_permission(
        &self,
        entry: &super::permission_state::Entry,
    ) -> crate::Result<bool> {
        match &self.ingress {
            Some(policy) => {
                let Some(answer) = entry.admitted_answer(policy)? else {
                    return Ok(false);
                };
                self.send_control_frame(&answer).await?;
            }
            None => {
                let Some(answer) = entry.answer() else {
                    return Ok(false);
                };
                self.send(&answer).await?;
            }
        }
        Ok(true)
    }

    // formal: blocked — Validate the supplied locator before examining a cached permission answer. | Admitted locator parsing, retained disposition and socket IO | Bind the locator to the requested session, preserve the first selected answer, and mark an orphaned response only through the existing waiter rule. | hosted::live::acp::tests::permission_tests::uncertainty::durable_locator_restores_bounded_state_and_wrong_session_is_refused
    pub(super) async fn bounded_permission_answer(
        &self,
        id: &str,
        locator: Option<&PermissionLocator>,
        session: &str,
        decision: PermissionDecision,
    ) -> crate::Result<()> {
        // Validate supplied authority even if an answer is already retained.
        let _restored_storage = match (&self.ingress, locator) {
            (Some(_), Some(locator)) => {
                if !crate::acp_permission::within_limit(locator.as_str()) {
                    return Err(permission_layout());
                }
                // This bounded parser/tree allowance also covers the locator's
                // smaller typed containers and String-to-Arc conversion. Keep
                // it until both restored choices and their temporary copies drop.
                Some(
                    self.json_pools
                        .as_ref()
                        .ok_or_else(permission_layout)?
                        .admit(locator.as_str().as_bytes())?,
                )
            }
            _ => None,
        };
        let restored = crate::acp_permission::validate_locator(
            locator,
            |value| value.as_str(),
            || crate::AdapterError::Rejected(text("permission locator exceeds its bound")),
            |locator| blocked_from_locator(id, locator, session),
        )?;
        let state = self
            .permission_state
            .as_ref()
            .expect("enabled permission policy");
        let entry = {
            let mut state = state.lock().await;
            crate::acp_permission::resolve(
                state.get(id),
                restored.as_ref(),
                || {
                    crate::AdapterError::Rejected(text(
                        "nothing is waiting for this permission answer",
                    ))
                },
                |restored| {
                    state.remember(
                        id,
                        &restored.call,
                        &restored.options,
                        restored.owns_prompt_waiter,
                    )
                },
            )?
        };
        entry.select(decision);
        if rules::permission_reply(locator.is_some(), entry.owns_prompt_waiter) {
            self.orphaned_prompt_response.store(true, Ordering::SeqCst);
        }
        // The entry and its reservation survive uncertainty, cancellation and
        // conflicting retries. Only the attachment's final owner releases it.
        self.replay_permission(&entry).await.map(|_| ())
    }
}

// formal: no decision — Construct the fixed permission-layout rejection.
fn permission_layout() -> crate::AdapterError {
    crate::AdapterError::Rejected(text("permission ownership layout is invalid"))
}
