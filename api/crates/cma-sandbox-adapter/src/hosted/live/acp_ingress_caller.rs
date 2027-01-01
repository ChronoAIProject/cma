//! Explicit admitted socket and queue ports, independent of legacy flags.

use crate::ingress_budget::diagnostic::text;
#[cfg(test)]
use crate::ingress_budget::AdmittedSocket;
use crate::ingress_budget::{IngressWorkScope, SharedOwned};
use crate::{RuntimeOutputReceipt, RuntimeOutputSource};
use crate::hosted_acp_ingress as ingress_owner;
use crate::hosted_acp_ingress_policy::{
    control_reply_result, control_write_route, ingress_control_size_allowed, ingress_terminal_allowed,
    ingress_update_route, positive_attachment_count, terminal_diagnostic_size, ControlWriteRoute,
    UpdateRoute,
};
use crate::hosted_acp_typed_policy::{typed_layout_mul, typed_peak};
pub(in crate::hosted::live) use ingress_owner::valid_prompt_id;

#[path = "acp_ingress_typed_caller.rs"]
pub(in crate::hosted::live) mod typed;

#[path = "acp_ingress_identity_caller.rs"]
pub(in crate::hosted::live) mod identity;

#[path = "acp_ingress_components_bridge.rs"]
pub(super) mod components;

pub(in crate::hosted::live) type PreparedUpdate =
    Result<crate::RuntimeOutputUpdate, SharedOwned<crate::hosted::live::runtime_decode::Error>>;

/// Compose conversation storage with the consumer/transport bounds. The
/// attachment count is enforced by admit_attachment before transport
/// startup; queued codec/source frames and other transports belong in
/// additional_control under their separately enforced limits.
// formal: blocked — Bound all original concurrent attachments and transformation work. | Pinned type layouts and ingress sizing | Check nonzero attachments, checked scaling and actual process storage before attaching the limit. | hosted::live::acp::ingress::startup_tests::class_bounds_derive_progress_floors_from_attachment_and_layout_limits
pub fn conversation_bounds(
    total_bytes: usize,
    maximum_attachments: usize,
    additional_control: crate::ingress_budget::AllocationPlan,
    consumer_transformation: crate::ingress_budget::AllocationPlan,
) -> crate::Result<crate::ingress_budget::ClassBounds> {
    use crate::ingress_budget::{AllocationPlan, ClassBounds};
    if !positive_attachment_count(maximum_attachments) {
        return Err(crate::AdapterError::Rejected(text(
            "attachment limit must be positive",
        )));
    }
    // One serial reader and one serial input worker can each build/send a
    // control reply while the independent ACK task owns a dequeued source.
    let reply = AllocationPlan::new(
        "control reply overlap",
        &[
            crate::hosted::live::permission_state::reply_plan()?.requested_bytes(),
            4097 + crate::ingress_budget::sizing::shared_owner_bytes::<Message>(),
        ],
    )?
    .requested_bytes();
    let diagnostics = crate::ingress_budget::diagnostic::scope_entry_plan()?.requested_bytes();
    let attachment = AllocationPlan::new(
        "attachment control",
        &[
            crate::RuntimeOutputReceipt::control_bound::<tokio_tungstenite::tungstenite::Message>(128)?.requested_bytes(),
            2 * reply,
            1024,        // Input worker's validated conversation-id copy.
            diagnostics, // Serial reader can overlap the independent ACK task.
            diagnostics,
        ],
    )?
    .requested_bytes();
    let all = typed_layout_mul(attachment, maximum_attachments).ok_or_else(|| {
        crate::AdapterError::Rejected(text("attachment control layout overflow"))
    })?;
    ClassBounds::new(
        total_bytes,
        AllocationPlan::new(
            "concurrent control",
            &[all, additional_control.requested_bytes()],
        )?,
        AllocationPlan::new(
            "largest complete transformation",
            &[typed_peak(typed::maximum_working_bytes()?, consumer_transformation.requested_bytes())],
        )?,
    )?
    .with_process_storage(components::storage_plan()?)?
    .with_attachment_limit(maximum_attachments)
}

impl super::Bridge {
    // formal: blocked — Admit and send a correlated control reply with its original error ownership. | Serde JSON, counted ingress and async transport | Check the actual admitted correlation before reserving and building the reply. Drop its storage before applying the checked send result. | hosted::live::acp::ingress::tests::control_replies_keep_the_original_retired_route_and_error_ownership
    pub(in crate::hosted::live) async fn control_reply(
        &self,
        call: &serde_json::Value,
        build: impl FnOnce() -> serde_json::Value,
    ) -> crate::Result<()> {
        let storage = self
            .ingress
            .as_ref()
            .map(|policy| {
                if !crate::hosted::live::acp_correlation::valid_call_with_policy(call, true) {
                    return Err(crate::AdapterError::Rejected(text(
                        "control reply correlation exceeds its bound",
                    )));
                }
                policy.reserve(
                    crate::ingress_budget::IngressClass::Control,
                    crate::hosted::live::permission_state::reply_plan()?,
                )
            })
            .transpose()?;
        let frame = build();
        let sent = self.send_control_frame(&frame).await;
        drop(frame);
        drop(storage);
        control_reply_result(self.ingress.is_some(), sent)
    }

    // formal: blocked — Send the frame through original Data admission. | Async ACP writer | Forward the exact frame and original class. | hosted::live::acp::ingress::tests::prompt_admission_failure_does_not_publish_a_native_terminal
    pub(super) async fn send_admitted_frame(&self, frame: &serde_json::Value) -> crate::Result<()> {
        self.send_admitted_class(frame, crate::ingress_budget::IngressClass::Data)
            .await
    }

    // formal: blocked — Select the original control writer from the actual optional retirement observation. | AtomicBool, counted ingress and async socket | Leave legacy sends with the ordinary writer. Refuse retired admitted sends before any control allocation. | hosted::live::acp::ingress::tests::control_replies_keep_the_original_retired_route_and_error_ownership
    pub(in crate::hosted::live) async fn send_control_frame(
        &self,
        frame: &serde_json::Value,
    ) -> crate::Result<()> {
        let retired = self.ingress.as_ref().map(|_| {
            self.retired.load(std::sync::atomic::Ordering::SeqCst)
        });
        match control_write_route(retired) {
            ControlWriteRoute::Legacy => self.send(frame).await,
            ControlWriteRoute::Retired => Err(super::write::retired_before_write(false)),
            ControlWriteRoute::Admitted => {
                self.send_admitted_class(frame, crate::ingress_budget::IngressClass::Control)
                    .await
            }
        }
    }

    // formal: blocked — Admit the original complete encoded frame before constructing it. | Serde serialization and ingress reservation | Check the original encoded length and selected class, then build the conversation-lane frame inside its admitted scope. | hosted::live::acp::ingress::tests::committed_ack_progresses_while_data_is_exhausted
    async fn send_admitted_class(
        &self,
        frame: &serde_json::Value,
        class: crate::ingress_budget::IngressClass,
    ) -> crate::Result<()> {
        let length = ingress_owner::wire_length(frame).map_err(|_| {
            crate::AdapterError::Rejected(text("ACP frame exceeds its encoding bound"))
        })?;
        if !ingress_control_size_allowed(class == crate::ingress_budget::IngressClass::Control, length) {
            return Err(crate::AdapterError::Rejected(text(
                "control reply exceeds its supported layout",
            )));
        }
        let storage = self
            .ingress
            .as_ref()
            .expect("admitted write dispatch")
            .reserve(
                class,
                crate::ingress_budget::AllocationPlan::new(
                    "conversation serialization",
                    &[
                        length + 1,
                        crate::ingress_budget::sizing::shared_owner_bytes::<Message>(),
                    ],
                )?,
            )?;
        let scope = IngressWorkScope::new(storage);
        scope
            .run_io(async {
                let mut bytes = Vec::with_capacity(length + 1);
                bytes.push(super::LANE_CONVERSATION);
                serde_json::to_writer(&mut bytes, frame).map_err(|_| {
                    crate::AdapterError::Rejected(text("ACP frame could not be encoded"))
                })?;
                self.write_owned(Message::Binary(bytes)).await
            })
            .await
    }

    // formal: blocked — Preserve the original optional delivery owner and immutable reservation. | Ingress reservation and retained JSON | Return the original frame for legacy, or add exactly the admitted delivery scope before publication. | hosted::live::acp::ingress::tests::complete_delivery_clones_share_receipt_and_hold_storage_until_last_drop
    pub(in crate::hosted::live) fn prepare_delivery(
        &self,
        frame: crate::hosted::live::retained_json::JsonFrame,
    ) -> crate::Result<crate::hosted::live::retained_json::JsonFrame> {
        let Some(policy) = &self.ingress else {
            return Ok(frame);
        };
        // Receipt: validated session (1024 bytes), UUID, hex digest and its
        // old/new formatting capacity. Passive activity can also allocate an
        // evidence wrapper and a shared effect node beside the delivery owner.
        let storage = policy.reserve(
            crate::ingress_budget::IngressClass::Data,
            crate::ingress_budget::AllocationPlan::new(
                "immutable runtime delivery",
                &[
                    1024,
                    36,
                    3 * 64,
                    crate::ingress_budget::sizing::shared_owner_bytes::<crate::ConversationUpdate>(
                    ),
                    2 * size_of::<crate::ConversationUpdate>() + 2 * size_of::<usize>(),
                ],
            )?,
        )?;
        Ok(frame.with_delivery_storage(IngressWorkScope::new(storage)))
    }

    // formal: blocked — Prepare an admitted terminal only for the original response route. | Borrowed JSON, typed decode and retained scope | Keep the original method/ID check and complete diagnostic allowance before decoding or publishing. | hosted::live::acp::ingress::tests::recovered_terminal_keeps_its_original_owner_after_json_drops
    pub(in crate::hosted::live) fn prepare_terminal(
        &self,
        frame: &serde_json::Value,
    ) -> crate::Result<Option<crate::RuntimeOutputUpdate>> {
        let policy = self.ingress.as_ref();
        let Some(policy) = policy.filter(|_| {
            ingress_terminal_allowed(policy.is_some(), frame.get("method").is_some(), frame.get("id").is_some())
        }) else {
            return Ok(None);
        };
        // Terminal classification can substitute fixed diagnostics (each below
        // 512 bytes). Embedded credit JSON uses an unescape vector whose old
        // and new capacities can coexist, independently of the typed decoder.
        let embedded = typed::Shape::inspect(frame)?.string_bytes;
        let working = terminal_diagnostic_size(embedded)
            .ok_or_else(|| {
                crate::AdapterError::Rejected(text("terminal diagnostic layout overflow"))
            })?;
        let admission = typed::TypedAdmission::with_alternative_work::<crate::ConversationUpdate>(
            frame, policy, 512, working,
        )?;
        let update = admission.initialize(|| {
            crate::hosted::live::acp_turn::scoped_turn_outcome(
                crate::hosted::live::acp_turn::turn_outcome_with_policy(frame, true),
                true,
                frame
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .and_then(crate::PromptIdentity::parse),
            )
        });
        Ok(Some(crate::RuntimeOutputUpdate::from_admitted(
            update.into_shared()?,
        )))
    }

    // formal: blocked — Publish the admitted terminal with the exact original owner or use the legacy decoder. | Retained JSON and typed result custody | Require its prepared owner in admitted mode and keep both original diagnostics. | hosted::live::acp::ingress::tests::recovered_terminal_keeps_its_original_owner_after_json_drops
    pub(in crate::hosted::live) fn terminal_update(
        &self,
        frame: &crate::hosted::live::retained_json::JsonFrame,
    ) -> crate::Result<crate::ConversationUpdate> {
        if self.ingress.is_some() {
            let terminal = frame.prepared_terminal().ok_or_else(|| {
                crate::AdapterError::Rejected(text("terminal has no admitted owner"))
            })?;
            trace_terminal(&terminal);
            trace_credit_refusal(&terminal, &self.agent_correlation_digest);
            return Ok(crate::ConversationUpdate::RetainedEffect(terminal));
        }

        let terminal = crate::hosted::live::acp_turn::scoped_turn_outcome(
            crate::hosted::live::acp_turn::turn_outcome_with_policy(&**frame, self.json_pools.is_some()),
            true,
            frame
                .get("id")
                .and_then(serde_json::Value::as_str)
                .and_then(crate::PromptIdentity::parse),
        );
        trace_terminal(&terminal);
        trace_credit_refusal(&terminal, &self.agent_correlation_digest);
        Ok(terminal)
    }

    // formal: blocked — Dispatch only the original typed update route before admitting the observed update. | Serde JSON, typed admission and retained output | Select the actual policy, method and observation, then preserve permission or session ownership and decode error. | hosted::live::acp::ingress::tests::typed_pressure_refuses_before_cursor_effect_or_ack
    pub(in crate::hosted::live) fn prepare_update(
        &self,
        frame: &serde_json::Value,
        observed: bool,
    ) -> crate::Result<Option<PreparedUpdate>> {
        let policy = self.ingress.as_ref();
        let method = policy.and_then(|_| frame.get("method").and_then(serde_json::Value::as_str));
        let policy = match (ingress_update_route(policy.is_some(), method, observed), policy) {
            (UpdateRoute::Permission, Some(policy)) => return self.prepare_permission(frame, policy),
            (UpdateRoute::Session, Some(policy)) => policy,
            _ => return Ok(None),
        };
        let Some(update) = frame.get("params").and_then(|params| params.get("update")) else {
            return Ok(None);
        };
        let admission = typed::TypedAdmission::new::<crate::SessionUpdate>(update, policy)?;
        Ok(Some(
            match admission.decode::<crate::SessionUpdate>(update) {
                Ok(update) => Ok(crate::RuntimeOutputUpdate::from_admitted(
                    update.map(crate::ConversationUpdate::Said).into_shared()?,
                )),
                Err(error) => Err(error.into_shared()?),
            },
        ))
    }
}

#[cfg(test)]
use futures_util::{Sink, Stream};
#[cfg(test)]
use std::{
    pin::Pin,
    task::{Context, Poll},
};
use tokio::sync::mpsc;
#[cfg(test)]
use tokio_tungstenite::tungstenite::Error;
use tokio_tungstenite::tungstenite::Message;

#[path = "acp_ingress_socket_caller.rs"]
mod socket;
pub(super) use socket::{
    admitted, legacy, BridgeSink, BridgeSocket, BridgeSource, IncomingFrame, OwnedSocket,
};

pub(super) enum AckSender {
    Legacy(mpsc::Sender<RuntimeOutputSource>),
    Admitted(crate::runtime_output::AdmittedAckSender),
}

pub(super) enum AckReceiver {
    Legacy(mpsc::Receiver<RuntimeOutputSource>),
    Admitted(crate::runtime_output::AdmittedAckReceiver),
}

pub(super) enum Ack {
    Legacy(RuntimeOutputSource),
    Admitted(SharedOwned<RuntimeOutputSource>),
}

impl std::borrow::Borrow<RuntimeOutputSource> for Ack {
    // formal: no decision — Borrow the original source regardless of its storage representation.
    fn borrow(&self) -> &RuntimeOutputSource {
        match self {
            Self::Legacy(source) => source,
            Self::Admitted(source) => source,
        }
    }
}

impl AckSender {
    // formal: blocked — Construct the receipt with the same original acknowledgement sender. | Tokio channel and admitted receipt | Keep the original source and corresponding sender representation. | hosted::live::acp::ingress::tests::complete_delivery_clones_share_receipt_and_hold_storage_until_last_drop
    pub(super) fn receipt(&self, source: RuntimeOutputSource) -> RuntimeOutputReceipt {
        match self {
            Self::Legacy(sender) => RuntimeOutputReceipt::new(source, sender.clone()),
            Self::Admitted(sender) => RuntimeOutputReceipt::new_admitted(source, sender.clone()),
        }
    }
}

impl AckReceiver {
    // formal: blocked — Receive the original acknowledgement without discarding its owner. | Tokio mpsc and admitted source queue | Preserve the sender representation and retained charge on the dequeued source. | hosted::live::acp::ingress::tests::committed_ack_progresses_while_data_is_exhausted
    pub(super) async fn recv(&mut self) -> Option<Ack> {
        match self {
            Self::Legacy(receiver) => receiver.recv().await.map(Ack::Legacy),
            Self::Admitted(receiver) => receiver.recv().await.map(Ack::Admitted),
        }
    }
}

#[cfg(test)]
#[path = "acp_ingress_allocation_tests.rs"]
mod allocation_tests;

#[cfg(test)]
#[path = "acp_ingress_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "acp_ingress_fixture.rs"]
pub(in crate::hosted::live) mod fixture;

#[cfg(test)]
#[path = "acp_ingress_socket_tests.rs"]
mod socket_tests;

#[cfg(test)]
#[path = "acp_ingress_permission_tests.rs"]
mod permission_tests;

#[cfg(test)]
#[path = "acp_ingress_startup_tests.rs"]
mod startup_tests;

#[cfg(test)]
#[path = "acp_ingress_recovery_tests.rs"]
mod recovery_tests;

#[cfg(test)]
#[path = "acp_ingress_context_tests.rs"]
mod context_tests;

#[cfg(test)]
#[path = "acp_ingress_watch_tests.rs"]
mod watch_tests;

#[cfg(test)]
#[path = "acp_ingress_error_tests.rs"]
mod error_tests;

#[cfg(test)]
#[path = "acp_ingress_compatibility_tests.rs"]
mod compatibility_tests;

#[cfg(test)]
#[path = "acp_ingress_settings_tests.rs"]
mod settings_tests;

// formal: blocked — Project the original terminal capability and prompt identity for the checked credit diagnostic. | Tracing and terminal update representation | Preserve the optional original failure fields and suppress unrelated updates. | hosted::live::acp_credit_diagnostic_tests::credit_refusal_emits_safe_fields_for_both_terminal_decode_paths
fn trace_credit_refusal(update: &crate::ConversationUpdate, agent_correlation_digest: &str) {
    use crate::ConversationUpdate;
    let (capability, prompt_id) = match update {
        ConversationUpdate::FailedForPrompt {
            capability,
            prompt_id,
            ..
        } => (capability.as_deref(), Some(prompt_id.as_str())),
        ConversationUpdate::Failed { capability, .. } => (capability.as_deref(), None),
        _ => (None, None),
    };
    crate::acp_credit_diagnostic::trace_credit_refusal(
        capability,
        prompt_id,
        agent_correlation_digest,
    );
}

// formal: blocked — Record the original retained terminal correlation when an observer exists. | Tracing observer and correlation | Record the ACP receive stage for the actual terminal without exposing its prompt. | hosted::live::acp_credit_diagnostic_tests::terminal_observation_labels_the_acp_receive_boundary
fn trace_terminal(terminal: &crate::ConversationUpdate) {
    use crate::terminal_observation::{self, Correlation, Details, Stage};
    if let Some(observer) = terminal_observation::active() {
        if let Some(correlation) = Correlation::retained_terminal(terminal) {
            observer.record(correlation, Stage::AcpTerminalReceived, Details::default());
        }
    }
}
