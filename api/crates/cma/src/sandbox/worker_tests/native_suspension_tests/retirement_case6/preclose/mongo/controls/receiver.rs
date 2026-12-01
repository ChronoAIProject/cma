use std::sync::{Arc, Mutex};

use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::sandbox::agent_worker::support::effects::AgentOperationClaim;
use layer2_core::{sandbox::Sandbox, AgentId};
use layer3_adapter::wire::{
    v4::{StopAgentReceipt, StopAgentRequest, StopAgentResponse},
    FencedReceipt,
};
use layer3_adapter::{
    AdapterCapabilities, AgentOpenRequest, AgentSlot, ConversationChannel, ConversationUpdate,
    ResourceReading, Result, RuntimeAdoptionRequest, RuntimeHandle, RuntimeInspection,
    SandboxAdapter, SandboxSpec,
};

#[derive(Clone, Copy)]
pub(super) enum StopProof {
    WrongFence,
    SiblingSlot,
    LiveProcess,
    Exact,
}

pub(super) struct RecordingStop {
    runtime: Arc<dyn SandboxAdapter>,
    sibling: AgentSlot,
    next: Mutex<Option<StopProof>>,
    exchanges: Mutex<Vec<StopExchange>>,
}

struct StopExchange {
    handle: RuntimeHandle,
    request: StopAgentRequest,
    response: StopAgentResponse,
}

impl RecordingStop {
    pub(super) fn new(runtime: Arc<dyn SandboxAdapter>, sibling: &AgentId) -> Self {
        Self {
            runtime,
            sibling: AgentSlot::new(sibling.as_str()),
            next: Mutex::new(None),
            exchanges: Mutex::default(),
        }
    }

    pub(super) fn reply_with(&self, proof: StopProof) {
        assert!(self.next.lock().unwrap().replace(proof).is_none());
    }

    pub(super) fn last_acknowledgement(&self) -> DurableAgentControlReceipt {
        let exchanges = self.exchanges.lock().unwrap();
        let exchange = exchanges.last().unwrap();
        DurableAgentControlReceipt::Stop {
            provenance: exchange.request.provenance.clone().unwrap(),
            response: exchange.response.clone(),
        }
    }

    pub(super) fn assert_requests(
        &self,
        claim: &AgentOperationClaim,
        parent: &Sandbox,
        id: &AgentId,
    ) {
        let exchanges = self.exchanges.lock().unwrap();
        assert_eq!(exchanges.len(), 4);
        let lease = &claim.context.lease;
        let binding = parent.runtime.as_ref().unwrap();
        for StopExchange {
            handle, request, ..
        } in exchanges.iter()
        {
            assert_eq!(handle.as_str(), binding.runtime_id);
            assert_eq!(request.authority_fence, lease.op_fence);
            assert_eq!(request.request.slot.as_str(), id.as_str());
            assert_eq!(
                request.request.rt_op_id,
                lease
                    .effect_keys(id.as_str())
                    .supervisor_operation_key("stop_agent")
                    .as_str()
            );
            let provenance = request.provenance.as_ref().unwrap();
            assert_eq!(provenance.originating_fence, lease.originating_fence());
            assert_eq!(
                provenance.workspace_id.as_deref(),
                Some(claim.workspace_id.as_str())
            );
            assert_eq!(provenance.runtime.sandbox_id, parent.id.as_str());
            assert_eq!(
                provenance.runtime.generation,
                binding.provision_generation.unwrap()
            );
            assert_eq!(
                Some(provenance.runtime.boot_id.as_str()),
                binding.boot_id.as_deref()
            );
            assert_eq!(provenance.runtime.home_identity, claim.home_identity);
        }
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for RecordingStop {
    fn capabilities(&self) -> AdapterCapabilities {
        self.runtime.capabilities()
    }

    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<Option<RuntimeInspection>> {
        self.runtime.inspect_runtime(request).await
    }

    async fn stop_agent(
        &self,
        handle: &RuntimeHandle,
        request: &StopAgentRequest,
    ) -> Result<StopAgentResponse> {
        let proof = self
            .next
            .lock()
            .unwrap()
            .take()
            .expect("fixture Stop proof");
        let (fence, slot, live_processes) = match proof {
            StopProof::WrongFence => (request.authority_fence + 1, request.request.slot.clone(), 0),
            StopProof::SiblingSlot => (request.authority_fence, self.sibling.clone(), 0),
            StopProof::LiveProcess => (request.authority_fence, request.request.slot.clone(), 1),
            StopProof::Exact => (request.authority_fence, request.request.slot.clone(), 0),
        };
        let response = FencedReceipt::new(
            fence,
            StopAgentReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                slot,
                live_processes,
            },
        );
        self.exchanges.lock().unwrap().push(StopExchange {
            handle: handle.clone(),
            request: request.clone(),
            response: response.clone(),
        });
        Ok(response)
    }

    async fn provision(&self, _: &SandboxSpec) -> Result<RuntimeHandle> {
        panic!("Agent Stop must retain the original runtime")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        panic!("Agent Stop must not reconnect the conversation")
    }

    async fn resources(&self, _: &RuntimeHandle) -> Result<ResourceReading> {
        panic!("resource usage is not Stop finality")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
        panic!("Agent Stop must preserve the Sandbox runtime")
    }
}
