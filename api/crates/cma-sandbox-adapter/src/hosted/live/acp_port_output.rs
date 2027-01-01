//! Hold domain frames through native identity verification, preserving wire order.
use crate::acp_evidence as rules;

use crate::ingress_budget::diagnostic::text;
use std::sync::Arc;

use crate::ingress_budget::IngressBudget;
#[cfg(test)]
use futures_util::SinkExt as _;
use sha2::{Digest as _, Sha256};
#[cfg(test)]
use tokio::sync::mpsc;
use tokio::sync::Semaphore;
use tokio_tungstenite::tungstenite::Message;

use super::{Bridge, LANE_OUTPUT_ACK, MAX_FRAME_BYTES};
use crate::hosted::live::update_relay::UpdateRelay;
use crate::{AdapterError, ConversationUpdate, RuntimeOutputSource};

const STARTUP_BYTES: usize = 8 * 1024 * 1024;
use crate::acp_output as native;
pub(super) use crate::acp_output::HEADER_BYTES;

#[path = "acp_port_output_memory.rs"]
mod memory;
use memory::OutputQueue;
pub(super) use memory::{HeldOutput, OutputCapability};

#[cfg(test)]
#[path = "acp_output_component_tests.rs"]
mod component_tests;

pub(super) struct ReliableOutput {
    stream: uuid::Uuid,
    pub(super) boot_equal: Option<bool>,
    last_received: Option<u64>,
    session: Option<String>,
    queued: OutputQueue,
    raw_budget: Option<Arc<Semaphore>>,
    aggregate: Option<IngressBudget>,
    json_pools: Option<crate::hosted::live::retained_json::JsonPools>,
    queued_bytes: usize,
    acknowledgements: super::ingress::AckSender,
    durable_progress: super::progress::ProgressSender<u64>,
    activated: super::progress::ProgressSender<bool>,
    session_storage: Option<crate::ingress_budget::ReservationBundle>,
}

pub(super) struct OutputAckState {
    stream: uuid::Uuid,
    progress: super::progress::ProgressSender<u64>,
}

impl ReliableOutput {
    // formal: blocked — Bind the retained stream to its ACK owner, queue and progress watches. | Tokio progress watches, Ingress ownership and shared semaphore | Build both watches under the supplied policy and preserve the same empty queue and absent received cursor. | hosted::live::acp::output::coordinator_tests::process_pressure_refuses_before_cursor_but_durable_ack_still_progresses
    pub(super) fn new(
        stream: uuid::Uuid,
        acknowledgements: super::ingress::AckSender,
        bounded: bool,
        json_pools: Option<crate::hosted::live::retained_json::JsonPools>,
        aggregate: Option<IngressBudget>,
        policy: Option<&crate::ingress_budget::IngressOwnershipPolicy>,
    ) -> crate::Result<Self> {
        Ok(Self {
            stream,
            boot_equal: None,
            json_pools,
            aggregate,
            last_received: None,
            session: None,
            queued: OutputQueue::new(bounded),
            raw_budget: memory::process_budget(bounded),
            queued_bytes: 0,
            acknowledgements,
            durable_progress: super::progress::ProgressSender::new(0, policy)?,
            activated: super::progress::ProgressSender::new(false, policy)?,
            session_storage: None,
        })
    }

    // formal: blocked — Restore the existing claimed prefix to both read and durable progress. | Tokio progress sender | Only a supplied retained prefix initializes both cursors. | hosted::live::acp::tests::output_tests::owned::owned_terminal_interleaving_preserves_receipts_and_rejects_late_ack_for_three_epochs
    pub(super) fn set_acknowledged_prefix(&mut self, prefix: Option<u64>) {
        if let Some(prefix) = prefix {
            self.last_received = Some(prefix);
            self.durable_progress.send_replace(prefix);
        }
    }
}

impl Bridge {
    // Capture before processing frames. Delivery may hold the output mutex
    // while waiting for a bounded relay; durable ACKs must not need that mutex.
    // formal: blocked — Capture an ACK capability tied to the current output stream. | Tokio output mutex and progress sender | Clone the owner while holding the mutex. Later ACK I/O must not require that lock. | hosted::live::acp::output::coordinator_tests::process_pressure_refuses_before_cursor_but_durable_ack_still_progresses
    pub(super) async fn output_ack_state(&self) -> Option<OutputAckState> {
        let state = self.output.as_ref()?.lock().await;
        Some(OutputAckState {
            stream: state.stream,
            progress: state.durable_progress.clone(),
        })
    }

    // formal: blocked — Expose the legacy progress receiver only after activation. | Tokio watch receiver | Require both output state and an active session before deriving the legacy receiver. | hosted::live::acp::tests::output_tests::startup_idle_deadline_advances_only_after_durable_ack_progress
    pub(in crate::hosted::live) async fn output_progress(
        &self,
    ) -> Option<tokio::sync::watch::Receiver<u64>> {
        let state = self.output.as_ref()?.lock().await;
        state.session.as_ref()?;
        state.durable_progress.legacy_receiver()
    }

    // formal: blocked — Expose a scoped progress observation only for active output. | Tokio output lock and charged observation | Observe the original stream progress only when it has a verified session. | hosted::live::acp::output::memory::tests::retained_identity_checks_queued_session_frames_before_activation
    pub(in crate::hosted::live) async fn output_observation(
        &self,
    ) -> Option<crate::ingress_budget::observation::DeliveryWatchReceiver<u64>> {
        let state = self.output.as_ref()?.lock().await;
        state.session.as_ref()?;
        Some(state.durable_progress.observe())
    }

    // formal: blocked — Observe activation through its original output latch. | Tokio output lock and bounded observation | Clone the activation observer only when retained output exists. | hosted::live::acp::reader::progress_tests::all_attachment_readers_and_full_ack_queues_progress_under_data_pressure
    pub(super) async fn output_activation(
        &self,
    ) -> Option<crate::ingress_budget::observation::DeliveryWatchReceiver<bool>> {
        let state = self.output.as_ref()?.lock().await;
        Some(state.activated.observe())
    }

    // formal: blocked — Admit only a valid advancing retained frame to its original owner. | Ingress reservation, Tokio queue, Serde JSON and relay | Check stream and cursor, reserve before copying, and preserve the existing cursor behavior on legacy or admitted delivery. | hosted::live::acp::output::budget_tests::pressure_refuses_before_cursor_effect_and_receipt_then_same_cursor_recovers
    pub(super) async fn receive_output(
        &self,
        bytes: &[u8],
        updates: &UpdateRelay,
    ) -> crate::Result<()> {
        self.check_owner().await?;
        let fail = || AdapterError::Rejected(text("invalid retained runtime output position"));
        let state = self.output.as_ref().ok_or_else(fail)?;
        let position = native::Position::parse(bytes, MAX_FRAME_BYTES).ok_or_else(fail)?;
        let mut state = state.lock().await;
        let (stream, cursor) = position
            .accept(state.stream, state.last_received)
            .ok_or_else(fail)?;
        if state.session.is_some() {
            self.drain_locked_output(&mut state, updates).await?;
        }
        if self.output_json_budget && state.json_pools.is_none() {
            super::super::output_json_budget::validate(&bytes[HEADER_BYTES..])
                .map_err(super::super::output_json_budget::adapter_error)?;
        }
        if state.session.is_none()
            && !rules::output_startup(state.queued_bytes, bytes.len(), STARTUP_BYTES)
        {
            return Err(AdapterError::Unavailable(text(
                "retained runtime startup output exceeded its bound",
            )));
        }
        // Refuse before copying, queue allocation, accepted cursor, or effects.
        let storage = memory::reserve(
            state.raw_budget.as_ref(),
            bytes.len() - HEADER_BYTES,
            state.aggregate.as_ref(),
        )?;
        let decoded = state
            .json_pools
            .as_ref()
            .map(|pools| pools.decode(&bytes[HEADER_BYTES..]))
            .transpose()?;
        let sign_in = match (&state.json_pools, &decoded) {
            (Some(pools), Some(frame)) => pools.admit_sign_in(frame)?,
            _ => None,
        };
        let observation = match (&state.json_pools, &decoded) {
            (Some(pools), Some(frame)) => pools.admit_observation(frame)?,
            _ => None,
        };
        let decoded = decoded
            .map(|frame| {
                let prepared = self.prepare_update(&frame, observation.is_some())?;
                let terminal = self.prepare_terminal(&frame)?;
                let frame = frame
                    .with_prepared_update(prepared)
                    .with_prepared_terminal(terminal);
                self.prepare_delivery(frame)
            })
            .transpose()?;
        let mut held = HeldOutput {
            cursor,
            payload: bytes[HEADER_BYTES..].to_vec(),
            decoded,
            prepared: None,
            sign_in,
            observation,
            _storage: storage,
        };
        if self.ingress.is_none()
            && !self.bounded_raw_output
            && state.json_pools.is_none()
            && self.permission_state.is_none()
            && !updates.bounded()
        {
            state.last_received = Some(cursor);
        }
        if state.session.is_none() {
            if self.bootstrap_output(&held).await {
                let effect = self.capture_output(&mut held).await?;
                held.prepared = Some(match effect {
                    // Owner authentication must remain visible before session creation.
                    Some(notice)
                        if matches!(notice.effect(), ConversationUpdate::SignInRequired { .. }) =>
                    {
                        updates.send(notice).await;
                        None
                    }
                    other => other,
                });
            }
            state.queued_bytes += bytes.len();
            state.queued.push_back(held);
            state.last_received = Some(cursor);
            return Ok(());
        }
        self.deliver_output(&state, held, updates).await?;
        state.last_received = Some(cursor);
        Ok(())
    }

    // formal: blocked — Deliver bootstrap responses before session activation when their owner is known. | Serde JSON and pending caller lock | Hold updates, permissions and prompt replies. Only other methods or a tracked non-prompt reply may advance bootstrap. | hosted::live::acp::tests::output_tests::startup::retained_backlog_over_256_keeps_terminal_and_receipts_ordered_through_handshake
    async fn bootstrap_output(&self, held: &HeldOutput) -> bool {
        let Some(frame) = held.frame() else {
            return false;
        };
        match frame.get("method").and_then(serde_json::Value::as_str) {
            Some("session/update" | "session/request_permission") => false,
            Some(_) => true,
            None => {
                let Some(id) = frame.get("id").and_then(serde_json::Value::as_str) else {
                    return false;
                };
                self.pending
                    .lock()
                    .await
                    .get(id)
                    .is_some_and(|waiting| !waiting.prompt)
            }
        }
    }

    // formal: blocked — Commit at most one typed effect for the original frame. | Scoped delivery quota and temporary update relay | Retain the decoded owner and original optional notices, and refuse a legacy frame with multiple captured effects. | hosted::live::acp::output::json_retention_tests::reply_outlives_raw_capture_and_receipt_then_releases_on_last_consumer
    async fn capture_output(
        &self,
        held: &mut HeldOutput,
    ) -> crate::Result<Option<ConversationUpdate>> {
        if let Some(policy) = &self.ingress {
            let (capture, effect) = UpdateRelay::capture_admitted(policy)?;
            let frame = held.decoded.as_ref().ok_or_else(|| {
                AdapterError::Rejected(text("admitted output requires retained JSON"))
            })?;
            self.receive_admitted_frame(
                frame.clone(),
                &capture,
                held.sign_in.take(),
                held.observation.take(),
                frame.prepared_update(),
            )
            .await?;
            return effect.take();
        }
        let (capture, mut effects) = UpdateRelay::capture();
        let sign_in = held.sign_in.take();
        let observation = held.observation.take();
        match &held.decoded {
            Some(frame) => {
                self.receive_admitted_frame(
                    frame.clone(),
                    &capture,
                    sign_in,
                    observation,
                    frame.prepared_update(),
                )
                .await?
            }
            None => self.receive(&held.payload, &capture).await?,
        }
        let effect = effects.try_recv().ok();
        if effects.try_recv().is_ok() {
            return Err(AdapterError::Rejected(text(
                "one runtime frame produced multiple domain updates",
            )));
        }
        Ok(effect)
    }

    // formal: blocked — Verify queued owner evidence before activating the output stream. | Queue, Ingress quota and Tokio activation watch | Keep the old activation state on a mismatched frame. Store and charge the verified identity before announcing it. | hosted::live::acp::output::memory::tests::retained_identity_checks_queued_session_frames_before_activation
    pub(super) async fn arm_output_activation(&self, session: &str) -> crate::Result<()> {
        let Some(state) = &self.output else {
            return Ok(());
        };
        let mut state = state.lock().await;
        state.queued.try_for_each(|held| {
            held.skip_foreign_metadata(session, state.boot_equal)
                .map(|_| ())
        })?;
        if state.session.as_deref() == Some(session) {
            state.activated.send_replace(true);
            return Ok(());
        }
        let storage = self
            .ingress
            .as_ref()
            .map(|policy| {
                policy.reserve(
                    crate::ingress_budget::IngressClass::Data,
                    crate::ingress_budget::AllocationPlan::new(
                        "output conversation identity",
                        &[session.len()],
                    )?,
                )
            })
            .transpose()?;
        state.session = Some(session.to_owned());
        state.session_storage = storage;
        state.activated.send_replace(true);
        Ok(())
    }

    // formal: blocked — Drain only the existing output queue under its owner lock. | Tokio output mutex and relay | Skip absent state. Delegate with the original queue and existing relay. | hosted::live::acp::tests::output_tests::startup::retained_backlog_over_256_keeps_terminal_and_receipts_ordered_through_handshake
    pub(super) async fn drain_queued_output(&self, updates: &UpdateRelay) -> crate::Result<()> {
        let Some(state) = &self.output else {
            return Ok(());
        };
        let mut state = state.lock().await;
        self.drain_locked_output(&mut state, updates).await
    }

    // formal: blocked — Drain activated output in the original queue order. | Tokio relay and queue owner | Pre-activation leaves storage and order intact. Subtract each popped frame only as its reservation transfers or drops. | hosted::live::acp::tests::output_tests::startup::retained_backlog_over_256_keeps_terminal_and_receipts_ordered_through_handshake
    async fn drain_locked_output(
        &self,
        state: &mut ReliableOutput,
        updates: &UpdateRelay,
    ) -> crate::Result<()> {
        if state.session.is_none() {
            return Ok(());
        }
        while let Some(held) = state.queued.pop_front() {
            state.queued_bytes = state
                .queued_bytes
                .saturating_sub(held.payload.len() + HEADER_BYTES);
            self.deliver_output(state, held, updates).await?;
        }
        state.queued_bytes = 0;
        Ok(())
    }

    #[cfg(test)]
    pub(super) async fn activate_output(
        &self,
        session: &str,
        updates: &UpdateRelay,
    ) -> crate::Result<()> {
        self.arm_output_activation(session).await?;
        self.drain_queued_output(updates).await
    }

    // formal: blocked — Deliver one receipt for the exact verified stream, cursor and payload. | Tokio relay, retained attribution and shared delivery owner | Skip the permitted foreign metadata effects, preserve prepared work, and require admitted ownership before sending a covered receipt. | hosted::live::acp::output::memory::tests::foreign_metadata_gets_empty_receipts_without_observing_the_child_goal
    async fn deliver_output(
        &self,
        state: &ReliableOutput,
        mut held: HeldOutput,
        updates: &UpdateRelay,
    ) -> crate::Result<()> {
        let session = state.session.as_deref().ok_or_else(|| {
            AdapterError::Unavailable(text("output has no verified conversation"))
        })?;
        let update = if let Some(update_kind) =
            held.skip_foreign_metadata(session, state.boot_equal)?
        {
            tracing::warn!(method = "session/update", update_kind, stream = %state.stream, cursor = held.cursor, "skipped foreign ACP metadata");
            None
        } else {
            match held.prepared.take() {
                Some(effect) => effect,
                None => self.capture_output(&mut held).await?,
            }
        };
        let delivery_storage = held
            .decoded
            .as_ref()
            .and_then(|frame| frame.delivery_storage());
        if self.ingress.is_some() && delivery_storage.is_none() {
            return Err(AdapterError::Rejected(text(
                "runtime delivery has no admitted owner",
            )));
        }
        let source = RuntimeOutputSource {
            stream_id: state.stream.to_string(),
            cursor: held.cursor,
            native_conversation_id: session.to_owned(),
            payload_sha256: format!("{:x}", Sha256::digest(&held.payload)),
        };
        let delivery = ConversationUpdate::RuntimeOutput {
            receipt: state.acknowledgements.receipt(source),
            update: update.map(|update| match update {
                // Transfer the already admitted owner without another box
                // or an independent clone policy around its string payload.
                ConversationUpdate::RetainedEffect(effect) => effect,
                update => crate::RuntimeOutputUpdate::new(update, self.shared_runtime_output),
            }),
        };
        let delivery = match delivery_storage {
            Some(storage) => ConversationUpdate::RetainedEffect(
                crate::RuntimeOutputUpdate::from_admitted(storage.initialize(|| delivery)),
            ),
            None => delivery,
        };
        updates.send(delivery).await;
        Ok(())
    }

    // formal: blocked — Write an ACK for the exact current stream and positive cursor. | UUID parsing, control admission and Tokio socket | Reserve before writing. Publish progress only after the write and only if the proved cursor rule advances. | hosted::live::acp::tests::backpressure_tests::failure_tests::foreign_or_zero_ack_is_rejected_before_writing_or_advancing_progress
    pub(super) async fn acknowledge_output(
        &self,
        source: impl std::borrow::Borrow<RuntimeOutputSource>,
        state: Option<&OutputAckState>,
    ) -> crate::Result<()> {
        let source = source.borrow();
        let stream = uuid::Uuid::parse_str(&source.stream_id)
            .map_err(|_| AdapterError::Rejected(text("invalid output acknowledgement identity")))?;
        let state = state
            .filter(|state| state.stream == stream && source.cursor > 0)
            .ok_or_else(|| {
                AdapterError::Rejected(text("output acknowledgement changed its stream"))
            })?;
        let scope = self
            .ingress
            .as_ref()
            .map(|policy| {
                let plan = crate::ingress_budget::AllocationPlan::new(
                    "acknowledgement write",
                    &[
                        HEADER_BYTES + 1,
                        crate::ingress_budget::sizing::shared_owner_bytes::<Message>(),
                    ],
                )?;
                policy
                    .reserve(crate::ingress_budget::IngressClass::Control, plan)
                    .map(crate::ingress_budget::IngressWorkScope::new)
            })
            .transpose()?;
        let write = async {
            let mut bytes = Vec::with_capacity(HEADER_BYTES + 1);
            bytes.push(LANE_OUTPUT_ACK);
            bytes.extend_from_slice(stream.as_bytes());
            bytes.extend_from_slice(&source.cursor.to_be_bytes());
            self.write_owned(Message::Binary(bytes)).await
        };
        match scope {
            Some(scope) => scope.run_io(write).await?,
            None => write.await?,
        }
        state.progress.send_if_modified(|last| {
            if !rules::acknowledged_cursor(*last, source.cursor) {
                return false;
            }
            *last = source.cursor;
            true
        });
        Ok(())
    }
}

#[cfg(test)]
#[path = "acp_output_budget_tests.rs"]
mod budget_tests;

#[cfg(test)]
#[path = "acp_output_json_retention_tests.rs"]
mod json_retention_tests;

#[cfg(test)]
#[path = "acp_output_coordinator_tests.rs"]
mod coordinator_tests;

#[cfg(test)]
#[path = "acp_sign_in_retention_tests.rs"]
mod sign_in_retention_tests;

#[cfg(test)]
#[path = "acp_context_goal_ownership_tests.rs"]
mod context_goal_ownership_tests;

#[cfg(test)]
#[path = "acp_observation_retention_tests.rs"]
mod observation_retention_tests;

#[cfg(test)]
#[path = "acp_session_identity_startup_tests.rs"]
mod session_identity_startup_tests;

#[cfg(test)]
#[path = "acp_correlation_flow_tests.rs"]
mod correlation_flow_tests;
