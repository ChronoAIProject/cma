use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use super::acp::{Bridge, OpenedBridge, Socket, MAX_FRAME_BYTES};
#[cfg(test)]
use super::checkpoint_store::CheckpointArchiveStore;
use super::checkpoint_store::CheckpointArchiveStoreFactory;
use super::provider_endpoint::{NativeRuntimeIdentity, RuntimeEndpoint};
use super::{control_correlation, HostedAgentOpenSettings};
use crate::agent_sandbox::{RuntimeCapacityAuthority, RuntimeStreamKind, RuntimeWorkloadClass};
use crate::provider::SandboxClient;
#[cfg(test)]
use crate::wire::{FencedReceipt, FencedRequest};
use crate::wire::{RequestFrame, ResponseFrame};
use crate::{AdapterError, AgentSlot, ConversationChannel, ConversationUpdate, RuntimeHandle};

const SUPERVISOR_PORT: u16 = 9090;
const CONNECT_DEADLINE: Duration = Duration::from_secs(10);
const CONTROL_DEADLINE: Duration = Duration::from_secs(60 * 60);

/// Runtime data path, independent of Kubernetes resource allocation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NativeRuntimeTransport {
    #[default]
    Direct,
    KubernetesPortforward,
    KubernetesExec,
}

/// Concrete authenticated control and ACP transport for provider-hosted runtimes.
#[derive(Clone)]
pub struct ProviderHostedControlTransport {
    output_json_budget: bool,
    client: RuntimeDiscovery,
    owner_router: Option<Arc<crate::owner_control::OwnerControlRoute>>,
    http: reqwest::Client,
    desktop_http: reqwest::Client,
    archive_factory: Option<Arc<dyn CheckpointArchiveStoreFactory>>,
    state: Arc<Mutex<TransportState>>,
    subscriptions: Option<Arc<dyn super::HostedSubscriptionSource>>,
    open_reply_loss: Option<(String, Arc<dyn super::HostedOpenReplyLoss>)>,
    native_transport: NativeRuntimeTransport,
    stale_turn_image: Option<String>,
    runtime_capacity: Arc<RuntimeCapacityAuthority>,
    native_sessions: Arc<native_pool::session::PhysicalSessionGate>,
    coordinated_ingress: bool,
    retained_json: bool,
    bounded_raw_output: bool,
    bounded_permission_state: bool,
    bounded_update_relay: bool,
    shared_runtime_output: bool,
    native_close_agent_lane: bool,
    #[cfg(any(test, feature = "test-support"))]
    attachment_identity_lookups: Arc<std::sync::Mutex<BTreeMap<(RuntimeHandle, AgentSlot), usize>>>,
}

#[derive(Clone)]
enum RuntimeDiscovery {
    Provider(Arc<SandboxClient>),
    AgentSandbox(Arc<crate::agent_sandbox::AgentSandboxClient>),
}

#[derive(Default)]
struct TransportState {
    native_http_telemetry: Option<Arc<native_pool::telemetry::Pool>>,
    desktop_challenges: BTreeMap<String, desktop::Pending>,
    next_link_id: u64,
    next_attachment_mutation: u64,
    runtime_epochs: BTreeMap<RuntimeHandle, u64>,
    slot_epochs: BTreeMap<(RuntimeHandle, AgentSlot), u64>,
    bindings: BTreeMap<RuntimeHandle, BoundRuntime>,
    links: BTreeMap<(RuntimeHandle, AgentSlot), ActiveLink>,
    attachment_receipts: BTreeMap<(RuntimeHandle, AgentSlot), AttachmentReceipt>,
    attachment_order: BTreeMap<(RuntimeHandle, AgentSlot), AttachmentOrder>,
    native_http:
        BTreeMap<(RuntimeHandle, native_pool::NativeHttpLane), Arc<native_pool::NativeHttpSlot>>,
    native_ephemeral: BTreeMap<RuntimeHandle, Vec<native_transport::ephemeral::EphemeralFence>>,
    opening_attachments:
        BTreeMap<RuntimeHandle, Vec<std::sync::Weak<tokio::sync::watch::Sender<bool>>>>,
    open_control_active: Arc<std::sync::Mutex<std::collections::BTreeSet<RuntimeHandle>>>,
    ownership_renewals: Arc<std::sync::Mutex<BTreeMap<RuntimeHandle, usize>>>,
    revive_preparations: Arc<std::sync::Mutex<std::collections::BTreeSet<RuntimeHandle>>>,
    receiver_leases: BTreeMap<(String, String), ownership::ParkedReceiverLease>,
}

#[cfg(test)]
type BoundRuntime = cma_sandbox_adapter::hosted_provider_binding_state::BoundRuntime<Option<Arc<dyn CheckpointArchiveStore>>>;
#[cfg(not(test))]
type BoundRuntime = cma_sandbox_adapter::hosted_provider_binding_state::BoundRuntime<()>;

#[path = "provider_link_registration_caller.rs"]
mod link_registration;
use link_registration::VerifiedAttachment;

use cma_sandbox_adapter::hosted_attachment_order as attachment_order;
use attachment_order::{
    AttachmentDomain, AttachmentOperation, AttachmentOrder, AttachmentReceipt, LinkAuthority,
};

#[derive(Clone)]
struct ActiveLink {
    id: u64,
    authority: Option<LinkAuthority>,
    bridge: Arc<Bridge>,
    reader: tokio::task::AbortHandle,
    relay: tokio::task::AbortHandle,
    _ownership: Option<Arc<ownership::ReceiverLease>>,
}

#[derive(PartialEq, Eq)]
struct LinkStamp {
    runtime_epoch: u64,
    slot_epoch: u64,
    attachment: Option<u64>,
}

impl TransportState {
    fn link_stamp(&self, key: &(RuntimeHandle, AgentSlot)) -> LinkStamp {
        LinkStamp {
            runtime_epoch: self.runtime_epochs.get(&key.0).copied().unwrap_or(0),
            slot_epoch: self.slot_epochs.get(key).copied().unwrap_or(0),
            attachment: self.links.get(key).map(|link| link.id),
        }
    }

    fn take_link_at(
        &mut self,
        key: &(RuntimeHandle, AgentSlot),
        stamp: LinkStamp,
    ) -> Option<ActiveLink> {
        let current = self.link_stamp(key);
        if current.runtime_epoch != stamp.runtime_epoch
            || current.slot_epoch != stamp.slot_epoch
            || current
                .attachment
                .is_some_and(|id| Some(id) != stamp.attachment)
        {
            return None;
        }
        self.advance_slot_epoch(key);
        if let Some(order) = self.attachment_order.get_mut(key) {
            order.clear_invalidated_link();
        }
        self.links.remove(key)
    }

    fn advance_slot_epoch(&mut self, key: &(RuntimeHandle, AgentSlot)) {
        let epoch = self.slot_epochs.entry(key.clone()).or_default();
        *epoch = epoch.wrapping_add(1);
    }
}

impl ActiveLink {
    async fn stop(self) {
        self.reader.abort();
        self.relay.abort();
        self.bridge.retire().await;
    }
}

impl ProviderHostedControlTransport {
    pub fn with_owner_router(
        mut self,
        router: Arc<crate::owner_control::OwnerControlRoute>,
    ) -> Self {
        self.owner_router = Some(router);
        self
    }

    fn pin_output_policy(&self, settings: &mut HostedAgentOpenSettings) {
        settings.coordinated_ingress = self.coordinated_ingress;
        settings.retained_json = self.retained_json;
        settings.bounded_raw_output = self.bounded_raw_output;
        settings.bounded_permission_state = self.bounded_permission_state;
        settings.output_json_budget = self.output_json_budget;
        settings.shared_runtime_output = self.shared_runtime_output;
    }

    pub fn with_coordinated_ingress(mut self, enabled: bool) -> Self {
        self.coordinated_ingress = enabled;
        self
    }

    pub fn with_retained_json(mut self, enabled: bool) -> Self {
        self.retained_json = enabled;
        self
    }

    pub fn with_bounded_raw_output(mut self, enabled: bool) -> Self {
        self.bounded_raw_output = enabled;
        self
    }

    pub fn with_bounded_permission_state(mut self, enabled: bool) -> Self {
        self.bounded_permission_state = enabled;
        self
    }

    pub fn with_bounded_update_relay(mut self, enabled: bool) -> Self {
        self.bounded_update_relay = enabled;
        self
    }

    pub fn with_output_json_budget(mut self, enabled: bool) -> Self {
        self.output_json_budget = enabled;
        self
    }

    pub fn with_shared_runtime_output(mut self, enabled: bool) -> Self {
        self.shared_runtime_output = enabled;
        self
    }

    pub fn with_subscriptions(mut self, source: Arc<dyn super::HostedSubscriptionSource>) -> Self {
        self.subscriptions = Some(source);
        self
    }

    async fn open_epochs(&self, key: &(RuntimeHandle, AgentSlot)) -> (u64, u64) {
        let state = self.state.lock().await;
        (
            state.runtime_epochs.get(&key.0).copied().unwrap_or(0),
            state.slot_epochs.get(key).copied().unwrap_or(0),
        )
    }

    #[cfg(test)]
    async fn register_link(
        &self,
        key: (RuntimeHandle, AgentSlot),
        epochs: (u64, u64),
        opened: OpenedBridge,
        ownership: Option<ownership::ReceiverLease>,
    ) -> crate::Result<ConversationChannel> {
        self.register_link_with_fence(key, epochs, opened, ownership.map(Arc::new), None, None)
            .await
    }

    async fn mutation_close_stamp(
        &self,
        key: &(RuntimeHandle, AgentSlot),
        originating_fence: u64,
    ) -> Option<LinkStamp> {
        let state = self.state.lock().await;
        let authority = state.links.get(key)?.authority?;
        if authority.receipt_domain != Some(AttachmentDomain::Agent) {
            return None;
        }
        // Only a strictly older link is a proven target. A receipt replay
        // carries renewed authority and cannot identify a same-fence link.
        (authority.fence < originating_fence).then(|| state.link_stamp(key))
    }

    async fn close_link_at(&self, key: (RuntimeHandle, AgentSlot), stamp: LinkStamp) {
        let link = self.state.lock().await.take_link_at(&key, stamp);
        if let Some(link) = link {
            link.stop().await;
        }
    }

    #[cfg(test)]
    async fn close_link(&self, handle: &RuntimeHandle, agent_id: &AgentSlot) {
        let key = (handle.clone(), agent_id.clone());
        let stamp = self.state.lock().await.link_stamp(&key);
        self.close_link_at(key, stamp).await;
    }

    #[cfg(test)]
    async fn connect(
        &self,
        endpoint: &RuntimeEndpoint,
        agent_id: &AgentSlot,
    ) -> crate::Result<Socket> {
        let url = endpoint.conversation(agent_id.as_str())?;
        self.connect_url(
            endpoint,
            agent_id,
            url,
            None,
            RuntimeWorkloadClass::Ordinary,
        )
        .await
    }

    pub(super) async fn connect_url(
        &self,
        endpoint: &RuntimeEndpoint,
        _agent_id: &AgentSlot,
        mut url: url::Url,
        prepared: Option<crate::agent_sandbox::RuntimeStream>,
        class: RuntimeWorkloadClass,
    ) -> crate::Result<Socket> {
        url.query_pairs_mut().append_pair("outputAck", "1");
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|_| AdapterError::Rejected("runtime WebSocket URL is invalid".into()))?;
        let (name, value) = self.auth_header(endpoint);
        let mut value: http::HeaderValue = value
            .parse()
            .map_err(|_| AdapterError::Rejected("provider API key is not a valid header".into()))?;
        value.set_sensitive(true);
        request.headers_mut().insert(name, value);
        if let Some(owner) = crate::owner_protocol::current_header()? {
            request.headers_mut().insert(
                crate::owner_protocol::OWNER_HEADER,
                owner
                    .parse()
                    .map_err(|_| AdapterError::Rejected("invalid ownership header".into()))?,
            );
        }
        let config = WebSocketConfig {
            max_message_size: Some(MAX_FRAME_BYTES + 25),
            max_frame_size: Some(MAX_FRAME_BYTES + 25),
            ..WebSocketConfig::default()
        };
        if endpoint.native_binding().is_some() {
            let connected = async {
                let stream = match prepared {
                    Some(stream) => stream,
                    None => {
                        self.native_stream(
                            endpoint,
                            if class == RuntimeWorkloadClass::Continuity {
                                RuntimeStreamKind::ContinuityConversation
                            } else {
                                RuntimeStreamKind::Conversation
                            },
                        )
                        .await?
                    }
                };
                let (socket, _) =
                    tokio_tungstenite::client_async_with_config(request, stream, Some(config))
                        .await
                        .map_err(|_| {
                            AdapterError::Unavailable(
                                "runtime WebSocket over Kubernetes failed".into(),
                            )
                        })?;
                Ok(Box::new(socket) as Socket)
            };
            return tokio::time::timeout(CONNECT_DEADLINE, connected)
                .await
                .map_err(|_| {
                    AdapterError::Unavailable("runtime WebSocket connection timed out".into())
                })?;
        }
        let connected = tokio_tungstenite::connect_async_with_config(request, Some(config), false);
        let (stream, _) = tokio::time::timeout(CONNECT_DEADLINE, connected)
            .await
            .map_err(|_| {
                AdapterError::Unavailable("runtime WebSocket connection timed out".into())
            })?
            .map_err(|error| {
                AdapterError::Unavailable(format!("runtime WebSocket connection failed: {error}"))
            })?;
        Ok(Box::new(stream))
    }
}

#[path = "provider_control_caller.rs"]
mod control;
#[path = "native_http_pool_caller.rs"]
mod native_pool;
#[path = "provider_open_caller.rs"]
mod open;
#[path = "provider_ownership_caller.rs"]
mod ownership;
pub use ownership::{
    arm_prepared_revive_confirm, arm_prepared_revive_send, bind_prepared_revive_placement,
    has_prepared_revive_receiver, qualify_prepared_revive_receiver,
    with_pinned_sandbox_owner_renewal, PreparedReviveReceiver,
};

#[path = "native_status.rs"]
mod native_status;
#[path = "native_transport.rs"]
mod native_transport;
pub(crate) use native_transport::NativeHttpObservation;

#[path = "provider_transport_impl.rs"]
mod transport_impl;

#[path = "provider_desktop_caller.rs"]
mod desktop;

#[cfg(test)]
#[path = "provider_transport_tests.rs"]
mod tests;

#[path = "provider_discovery_caller.rs"]
mod discovery;

#[path = "provider_history_bridge.rs"]
mod history;

#[path = "provider_binding_caller.rs"]
mod binding;

#[path = "provider_capacity_proof_bridge.rs"]
mod capacity_proof;
#[path = "provider_stale_turn_caller.rs"]
mod stale_turn;
#[cfg(any(test, feature = "test-support"))]
#[path = "provider_transport_test_support.rs"]
mod test_support;

impl TransportState {
    // formal: blocked — Apply the verified attachment-proof route to the original receipt and link observations. | Rust BTreeMap lookup | Pass the selected domain, cached receipt and exact live link authority to attachment_proof_needed. | hosted::provider_transport::tests::attachment_order::registration::stop_requires_the_agent_fence_domain_to_close_a_proved_link
    pub(super) fn needs_attachment_proof(
        &self,
        key: &(crate::RuntimeHandle, crate::AgentSlot),
        domain: AttachmentDomain,
    ) -> bool {
        let selected = self
            .attachment_order
            .get(key)
            .and_then(|order| order.selected_domain);
        cma_sandbox_adapter::hosted_attachment_order_policy::attachment_proof_needed(
            selected,
            domain,
            self.attachment_receipts.contains_key(key),
            self.links.get(key).map(|link| {
                link.authority.and_then(|authority| authority.receipt_domain)
            }),
        )
    }
}
