use crate::ingress_budget::diagnostic::text;
use crate::acp_evidence as rules;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use super::update_relay::UpdateRelay;
use super::HostedAgentOpenSettings;
use crate::{
    AdapterError, ConversationChannel, ConversationInputSender, ConversationUpdate, PromptIdentity,
    PromptResponse,
};

pub(super) const PROTOCOL_VERSION: u32 = 1;
pub(super) const CALL_DEADLINE: Duration = Duration::from_secs(30);
pub(super) use crate::conversation_channel::RETAINED_HISTORY_IDLE_DEADLINE;
pub(super) const SIGN_IN_DEADLINE: Duration = Duration::from_secs(16 * 60);
const DECLARATION_DEADLINE: Duration = Duration::from_secs(10);
const INPUT_BUFFER: usize = 1;
pub(super) use crate::hosted_acp_write_policy::{LANE_CONVERSATION, MAX_FRAME_BYTES};
pub(super) const LANE_CONVERSATION_GAP: u8 = 0x03;
const LANE_RETAINED_OUTPUT: u8 = 0x04;
const LANE_OUTPUT_ACK: u8 = 0x05;

pub(super) trait ConversationSocket:
    futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
    + futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error>
    + Unpin
    + Send
{
}
impl<T> ConversationSocket for T where
    T: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin
        + Send
{
}
pub(super) type Socket = Box<dyn ConversationSocket>;
type Sink = ingress::BridgeSink;
type Pending = Shared<Mutex<ingress::identity::PendingCalls>>;

pub(super) mod shared {
    pub(in crate::hosted::live) use crate::acp_shared_binding::Shared;
    #[cfg(test)]
    use crate::ingress_budget::{AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy};
    #[cfg(test)]
    use std::sync::Arc;
    #[cfg(test)]
    mod tests {
        include!("acp_shared_tests.rs");
    }
}
use shared::Shared;

mod mutex {
    pub(super) use crate::acp_mutex_binding::BridgeMutex;
    #[cfg(test)]
    use crate::ingress_budget::{AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy};
    #[cfg(test)]
    mod tests {
        include!("acp_mutex_tests.rs");
    }
}
use mutex::BridgeMutex as Mutex;

#[path = "acp_declaration_bridge.rs"]
mod declaration;
use declaration::validate_ready;

#[path = "acp_ingress_caller.rs"]
pub(in crate::hosted::live) mod ingress;

use crate::acp_watch_binding as progress;

#[path = "acp_port_settings_admitted.rs"]
mod admitted_settings;

#[path = "acp_port_open.rs"]
mod open;

#[path = "acp_port_open_channel.rs"]
mod channel;

#[path = "acp_port_calls.rs"]
mod calls;
pub(super) use calls::rpc_result;

#[path = "acp_port_recovery.rs"]
mod recovery;

#[path = "acp_port_output.rs"]
mod output;

#[path = "acp_port_reader.rs"]
mod reader;

pub(super) struct PendingCall {
    pub(super) answer: tokio::sync::oneshot::Sender<super::retained_json::JsonFrame>,
    pub(super) prompt: bool,
    pub(super) _storage: Option<crate::ingress_budget::IngressWorkScope>,
}

pub(super) struct Blocked {
    pub(super) call: serde_json::Value,
    pub(super) options: Vec<crate::PermissionOption>,
    pub(super) owns_prompt_waiter: bool,
}

use crate::acp::Delivery;
type ConversationState = crate::acp::ConversationState<
    ConversationUpdate,
    crate::PermissionLevel,
    crate::ingress_budget::ReservationBundle,
>;

pub(super) struct Bridge {
    pub(super) ingress: Option<crate::ingress_budget::IngressOwnershipPolicy>,
    authority: Option<Arc<dyn crate::owner_protocol::TransportAuthority>>,
    pub(super) json_pools: Option<super::retained_json::JsonPools>,
    pub(super) bounded_raw_output: bool,
    pub(super) permission_state: Option<Mutex<super::permission_state::PermissionState>>,
    output_json_budget: bool,
    shared_runtime_output: bool,
    pub(super) agent_correlation_digest: String,
    pub(super) subscription: Option<super::subscriptions::SubscriptionBinding>,
    sink: Shared<Mutex<Sink>>,
    pub(super) pending: Pending,
    request_namespace: String,
    next_id: AtomicI64,
    recovery: Mutex<recovery::PromptRecovery>,
    conversation: Mutex<ConversationState>,
    output: Option<Mutex<output::ReliableOutput>>,
    pub(super) blocked: Mutex<HashMap<String, Blocked>>,
    pub(super) answered: Shared<Mutex<HashMap<String, serde_json::Value>>>,
    pub(super) owned_prompt_waiters: Shared<AtomicUsize>,
    pub(super) orphaned_prompt_response: AtomicBool,
    retired: AtomicBool,
    pub(super) instructions_support: AtomicU8,
    pub(super) context_refresh: Option<super::managed_context::HostedContextRefresh>,
    pub(super) context_goal: Mutex<Option<super::context_goal::ContextGoal>>,
    pub(super) recovering_context: AtomicU64,
    pub(super) retained_history_deadline: progress::ProgressSender<Option<tokio::time::Instant>>,
    _identity_storage: Option<crate::ingress_budget::ReservationBundle>,
}

pub(super) struct OpenedBridge<C = ConversationChannel, B = Arc<Bridge>> {
    pub(super) channel: C,
    pub(super) bridge: B,
    pub(super) reader: tokio::task::JoinHandle<()>,
    pub(super) relay: tokio::task::JoinHandle<()>,
}

struct OpeningTasks<B: std::ops::Deref<Target = Bridge>> {
    bridge: B,
    reader: tokio::task::AbortHandle,
    relay: tokio::task::AbortHandle,
    armed: bool,
}

impl<B: std::ops::Deref<Target = Bridge>> Drop for OpeningTasks<B> {
    // formal: blocked — Retire an opening bridge only while the open guard remains armed. | RAII and Tokio task abort handles | Set retirement before aborting both tasks. Leave the published bridge live after disarm. | hosted::live::acp::tests::reconnect_turn_tests::only_an_armed_open_guard_retires_the_bridge_and_cancels_both_tasks
    fn drop(&mut self) {
        if self.armed {
            // Do not suspend error publication on socket/task cleanup: a startup
            // recorder can otherwise see closed ACK ownership before the error.
            // The unpublished input drops too, releasing its idle writer.
            self.bridge.retired.store(true, Ordering::SeqCst);
            self.reader.abort();
            self.relay.abort();
        }
    }
}

impl Bridge {
    // formal: blocked — Update the deferred permission held by the live conversation. | Tokio Mutex | Store the original optional permission under the conversation lock. | hosted::live::acp::tests::backpressure_tests::retained_rejoin_tests::next_prompt_after_pinned_rejoin_requires_the_confirmed_permission
    pub(super) async fn defer_attach_permission(&self, permission: Option<crate::PermissionLevel>) {
        self.conversation.lock().await.deferred_permission = permission;
    }

    // formal: blocked — Read the deferred permission held by the live conversation. | Tokio Mutex | Return the original optional permission under the conversation lock. | hosted::live::acp::tests::backpressure_tests::retained_rejoin_tests::next_prompt_after_pinned_rejoin_requires_the_confirmed_permission
    pub(super) async fn deferred_attach_permission(&self) -> Option<crate::PermissionLevel> {
        self.conversation.lock().await.deferred_permission
    }

    // formal: blocked — Match the requested session under the original conversation lock. | Tokio mutex and borrowed session | An empty active slot or a different value cannot authorize delivery. | hosted::live::acp::ingress::error_tests::missing_session_diagnostic_refuses_text_before_allocation_under_pressure
    pub(super) async fn matches_session(&self, session: &str) -> bool {
        self.conversation.lock().await.active.as_deref() == Some(session)
    }

    // formal: blocked — Compare the active session only when its identity exists. | Tokio mutex and bounded unavailable diagnostic | Keep absent identity distinct from a nonmatching active identity. | hosted::live::acp::ingress::error_tests::missing_session_diagnostic_refuses_text_before_allocation_under_pressure
    pub(super) async fn matches_active_session(&self, session: &str) -> crate::Result<bool> {
        self.conversation
            .lock()
            .await
            .active
            .as_deref()
            .map(|active| active == session)
            .ok_or_else(|| AdapterError::Unavailable(text("runtime holds no conversation")))
    }

    // formal: blocked — Return the current session or the fixed unavailable diagnostic. | Tokio mutex and owned session text | Clone the active identity while holding the original lock. | hosted::live::acp::output::session_identity_startup_tests::common_activation_guard_still_refuses_invalid_and_changed_identities
    pub(super) async fn session(&self) -> crate::Result<String> {
        self.conversation
            .lock()
            .await
            .active
            .clone()
            .ok_or_else(|| AdapterError::Unavailable(text("runtime holds no conversation")))
    }

    // formal: blocked — Activate only a valid session and release its queued startup effects. | Tokio mutex, admitted allocation and async relay | Validate and reserve first. Preserve the active identity on refusal. Drain only matching startup updates and report losses once. | hosted::live::acp::output::session_identity_startup_tests::common_activation_guard_still_refuses_invalid_and_changed_identities
    pub(super) async fn activate_session(
        &self,
        session: String,
        updates: &UpdateRelay,
    ) -> crate::Result<()> {
        super::acp_session_identity::validate(&session)?;
        let storage = self
            .ingress
            .as_ref()
            .map(|policy| {
                policy.reserve(
                    crate::ingress_budget::IngressClass::Data,
                    crate::ingress_budget::AllocationPlan::new(
                        "active conversation identity",
                        &[session.len()],
                    )?,
                )
            })
            .transpose()?;
        let mut state = self.conversation.lock().await;
        if !state.activate(&session, storage) {
            return Err(AdapterError::Rejected(text(
                "bridge changed the active conversation identifier",
            )));
        }
        for (candidate, update) in std::mem::take(&mut state.startup) {
            if rules::route_session(&candidate, &session) {
                updates.send(update.without_prompt_evidence()).await;
            }
        }
        if state.losses() > 0 {
            updates
                .send(ConversationUpdate::Lost {
                    frames: state.losses(),
                })
                .await;
            let _ = state.take_losses();
        }
        Ok(())
    }

    // formal: blocked — Keep the live and startup dispatch cases distinct. | Tokio mutex and update relay | Unlock before delivering active updates. Discard foreign updates and refuse unowned admitted startup work. | hosted::live::acp::ingress::tests::admitted_startup_cannot_fall_through_to_unowned_legacy_queue
    pub(super) async fn route_update(
        &self,
        session: &str,
        update: ConversationUpdate,
        updates: &UpdateRelay,
    ) -> crate::Result<()> {
        let mut state = self.conversation.lock().await;
        match state.dispatch(session, update, self.ingress.is_some()) {
            Delivery::Send(update) => {
                drop(state);
                updates.send(self.scope_activity(update)).await;
            }
            Delivery::Foreign => tracing::warn!("discarding update for another conversation"),
            // Admitted startup frames stay in ReliableOutput until identity
            // acceptance. Never copy them into the legacy unowned queue.
            Delivery::Unowned => {
                return Err(AdapterError::Rejected(text(
                    "admitted update preceded conversation identity acceptance",
                )));
            }
            Delivery::Pending => {}
        }
        Ok(())
    }

    // formal: blocked — Scope the update using the actual live prompt-waiter observation. | Atomic prompt count and runtime update projection | Pass the same update and waiter condition to the lower activity projection. | hosted::live::acp::tests::fresh_bridge_tests::fresh_bridge_routes_startup_prompt_permission_cancel_and_gap_frames
    fn scope_activity(&self, update: ConversationUpdate) -> ConversationUpdate {
        let owns_prompt = self.owned_prompt_waiters.load(Ordering::SeqCst) > 0;
        super::acp_inbound::scope_activity(update, owns_prompt)
    }

    // formal: blocked — Register an ordinary RPC through the original request owner. | Tokio request admission, pending guard and socket | Pass the method and parameters unchanged and keep the ordinary call flag. | hosted::live::acp::tests::recovery_deadline_tests::fresh_initialize_retains_the_ordinary_rpc_deadline
    pub(super) async fn begin(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> crate::Result<ingress::identity::PendingReply> {
        self.begin_inner(method, params, false).await
    }

    // formal: blocked — Register a prompt with its existing optional request identity. | Tokio request admission and pending ownership | Use the prompt method and pass the original identity. Refuse a retired bridge before writing. | hosted::live::acp::tests::reconnect_turn_tests::retired_prompt_is_proven_unwritten_at_both_writer_guards
    pub(super) async fn begin_prompt(
        &self,
        params: serde_json::Value,
        prompt_id: Option<PromptIdentity>,
    ) -> crate::Result<ingress::identity::PendingReply> {
        self.begin_with_id("session/prompt", params, true, prompt_id)
            .await
    }

    // formal: blocked — Delegate admission with the caller’s method, parameters and prompt flag. | Tokio pending registration and frame write | Use the original generated-identity route with no supplied prompt ID. | hosted::live::acp::tests::recovery_deadline_tests::fresh_initialize_retains_the_ordinary_rpc_deadline
    async fn begin_inner(
        &self,
        method: &str,
        params: serde_json::Value,
        prompt: bool,
    ) -> crate::Result<ingress::identity::PendingReply> {
        self.begin_with_id(method, params, prompt, None).await
    }

    // formal: blocked — Keep request registration and prompt evidence tied to the frame write. | Atomic retirement, ingress quota, Tokio locks and sender | Check retirement first, reserve before framing, then register. On failed send remove this waiter and clear only its active prompt. | hosted::live::acp::tests::reconnect_turn_tests::retired_prompt_is_proven_unwritten_at_both_writer_guards
    async fn begin_with_id(
        &self,
        method: &str,
        params: serde_json::Value,
        prompt: bool,
        prompt_id: Option<PromptIdentity>,
    ) -> crate::Result<ingress::identity::PendingReply> {
        if self.retired.load(Ordering::SeqCst) {
            return Err(write::retired_before_write(prompt));
        }
        let _request_storage = self
            .ingress
            .as_ref()
            .map(|policy| {
                ingress::identity::request_scope(policy, &params, method, &self.request_namespace)
            })
            .transpose()?;
        let remembered_prompt = prompt_id.clone();
        let id = prompt_id.map_or_else(
            || {
                format!(
                    "cma-rpc-{}-{}",
                    self.request_namespace,
                    self.next_id.fetch_add(1, Ordering::SeqCst)
                )
            },
            |identity| identity.as_str().to_owned(),
        );
        let frame = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let waiting = self.pending.lock().await.register(&id, prompt)?;
        if prompt {
            if let Some(state) = &self.permission_state {
                state.lock().await.begin_prompt(&id);
            }
            if let Some(prompt_id) = remembered_prompt.clone() {
                self.remember_prompt(prompt_id).await;
            }
        }
        if let Err(error) = self.send_frame(&frame, prompt).await {
            self.pending.lock().await.remove(&id);
            if prompt {
                if let Some(prompt_id) = remembered_prompt {
                    self.clear_active_prompt_if(prompt_id.as_str()).await;
                }
            }
            return Err(error);
        }
        Ok(waiting)
    }
}

// formal: blocked — Split a nonempty wire frame into its original lane and remaining bytes. | Borrowed byte-slice split and runtime dispatch | Leave an empty frame absent and preserve every payload byte. | hosted::live::acp::tests::fresh_bridge_tests::lane_and_loss_count_preserve_empty_and_invalid_inputs
fn unframe(bytes: &[u8]) -> Option<(u8, &[u8])> {
    bytes.split_first().map(|(lane, payload)| (*lane, payload))
}

// formal: blocked — Extract the original unsigned frame-loss count. | Serde JSON dependency | Return absent for a missing or invalid count, preserving a valid unsigned count. | hosted::live::acp::tests::fresh_bridge_tests::lane_and_loss_count_preserve_empty_and_invalid_inputs
fn gap_count(payload: &[u8]) -> Option<u64> {
    serde_json::from_slice::<serde_json::Value>(payload)
        .ok()?
        .get("frames")?
        .as_u64()
}

pub(super) enum Outcome {
    Ended(PromptResponse),
    Failed {
        message: String,
        capability: Option<String>,
    },
}

#[path = "acp_write_bridge.rs"]
mod write;

#[cfg(test)]
#[path = "acp_tests.rs"]
pub(super) mod tests;

impl Bridge {
    // formal: blocked — Read the captured authority and map its checked write admission. | TransportAuthority observation and cross-crate Adapter | Call hosted::acp_ownership_policy::captured_acp_owner_allows_write on the original observation. | hosted::live::acp::tests::captured_owner_notification_reaches_the_bridge
    pub(super) async fn check_owner(&self) -> crate::Result<()> {
        if crate::acp_ownership::captured_acp_owner_allows_write(
            self.authority
                .as_ref()
                .map(|authority| authority.is_current()),
        ) {
            Ok(())
        } else {
            Err(AdapterError::Rejected(text("conversation owner expired")))
        }
    }

    // formal: blocked — Await the original captured authority's revocation notification. | TransportAuthority future and cross-crate Adapter | Forward the original optional notification to captured_owner_revoked. | hosted::live::acp::tests::captured_owner_notification_reaches_the_bridge
    pub(super) async fn owner_revoked(&self) {
        crate::acp_ownership::captured_owner_revoked(
            self.authority.as_ref().map(|authority| authority.revoked()),
        )
        .await;
    }

    // formal: blocked — Queue the original socket write under the captured owner. | Mutex and socket sink | Recheck captured_acp_owner_allows_write after locking the sink, then delegate to complete_captured_owner_write. | hosted::live::acp::tests::captured_owner_notification_reaches_the_bridge
    pub(super) async fn write_owned(&self, message: Message) -> crate::Result<()> {
        let write = async {
            let mut sink = self.sink.lock().await;
            // Recheck after queueing behind another sender, including ACKs.
            self.check_owner().await?;
            sink.send(message)
                .await
                .map_err(|_| AdapterError::Unavailable(text("conversation write failed")))
        };
        crate::acp_ownership::complete_captured_owner_write(
            self.authority.as_ref().map(|authority| authority.revoked()),
            write,
            || AdapterError::Rejected(text("conversation owner expired")),
            || AdapterError::Unavailable(text("owned conversation write timed out")),
        )
        .await
    }
}
