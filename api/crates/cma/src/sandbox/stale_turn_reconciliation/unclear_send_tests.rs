//! Drive the production worker over one unclear send with automatic stops off.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use layer2_core::agent_ownership::Authority;
use layer2_core::sandbox::{Agent, DurableAgentUpdateRecorder};
use layer3_adapter::stale_turn::{
    SealedOutput, StaleTurnEvidence, StaleTurnSeal, StaleTurnTarget, UNWRITTEN_VERSION,
};
use layer3_adapter::wire::v4::{
    InitializeWorkspaceRequest, InitializeWorkspaceResponse, RemoveWorkspaceRequest,
    RemoveWorkspaceResponse,
};
use layer3_adapter::{
    AdapterCapabilities, AgentOpenRequest, ConversationChannel, ConversationInputSender,
    ConversationUpdate, InspectionAdmission, ResourceReading, RetainedAgentSettings,
    RuntimeAdoptionRequest, RuntimeInspection, RuntimeObservation, RuntimeOutputSource,
    SandboxSpec,
};

use super::*;

/// The original runtime. It answers "never received" once it is allowed to.
struct OriginalRuntime {
    output: RuntimeOutputSource,
    answers: AtomicBool,
    declines: AtomicUsize,
    reads: AtomicUsize,
    stops: AtomicUsize,
}

#[async_trait::async_trait]
impl StaleTurnProducer for OriginalRuntime {
    async fn decline_unwritten(
        &self,
        request: &StaleTurnStopRequest,
        _: usize,
    ) -> Result<StaleTurnEvidence, StaleTurnHold> {
        self.declines.fetch_add(1, Ordering::SeqCst);
        if !self.answers.load(Ordering::SeqCst) {
            return Err(StaleTurnHold::Unconfirmed);
        }
        Ok(StaleTurnEvidence {
            seal: StaleTurnSeal {
                version: UNWRITTEN_VERSION,
                prompt_id: request.target.prompt().as_str().to_owned(),
                target: request.target.clone(),
                stop_receipt_id: request.rt_op_id.clone(),
                output: SealedOutput::Through {
                    source: self.output.clone(),
                },
            },
            bytes_read: 1,
        })
    }

    async fn observe_stale_turn_seal(
        &self,
        _: &StaleTurnTarget,
        _: usize,
    ) -> Result<StaleTurnEvidence, StaleTurnHold> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Err(StaleTurnHold::Unconfirmed)
    }

    async fn request_stale_turn_stop(&self, _: &StaleTurnStopRequest) -> Result<(), StaleTurnHold> {
        self.stops.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for OriginalRuntime {
    fn stale_turn_producer(&self, _: &RuntimeHandle) -> Option<&dyn StaleTurnProducer> {
        Some(self)
    }

    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("a turn check must not provision a runtime")
    }

    async fn runtime_inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
        panic!("a turn check must not list runtimes")
    }

    async fn inspect_runtime_after(
        &self,
        _: &RuntimeAdoptionRequest,
        _: &InspectionAdmission,
    ) -> layer3_adapter::Result<Option<RuntimeInspection>> {
        panic!("a turn check must not inspect a runtime")
    }

    async fn initialize_workspace(
        &self,
        _: &RuntimeHandle,
        _: &InitializeWorkspaceRequest,
    ) -> layer3_adapter::Result<InitializeWorkspaceResponse> {
        panic!("a turn check must not initialize a Workspace")
    }

    async fn remove_workspace(
        &self,
        _: &RuntimeHandle,
        _: &RemoveWorkspaceRequest,
    ) -> layer3_adapter::Result<RemoveWorkspaceResponse> {
        panic!("a turn check must not remove a Workspace")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        panic!("a turn check must not reconnect an Agent")
    }

    async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
        panic!("a turn check must not sample resources")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("a turn check must not tear down a runtime")
    }
}

/// The worker as composed in production, with only the runtime replaced.
pub(crate) struct UnclearSendCheck {
    worker: Worker,
    runtime: Arc<OriginalRuntime>,
    agent: AgentId,
    _output: tokio::sync::mpsc::Sender<ConversationUpdate>,
}

impl UnclearSendCheck {
    pub(crate) async fn attach(
        store: Arc<MongoSandboxStore>,
        manager: Arc<OwnershipCoordinator>,
        owner: &Arc<Authority>,
        agent: &Agent,
        output: RuntimeOutputSource,
    ) -> Self {
        let registry = Arc::new(LiveAgentRegistry::default());
        registry.install_ownership(manager.clone());
        let (send, receive) = tokio::sync::mpsc::channel(1);
        owner
            .run(async {
                let attachment = registry
                    .attach(
                        agent.id.clone(),
                        agent.conversation.conversation_id.clone().unwrap(),
                        agent.conversation.runtime_generation.unwrap(),
                        1,
                        agent.capabilities.clone(),
                        ConversationInputSender::spawn(1, |_| async { Ok(()) }),
                        receive,
                        DurableAgentUpdateRecorder::new(store.clone()),
                    )
                    .unwrap();
                registry.publish_and_activate(&attachment).unwrap();
            })
            .await
            .unwrap();
        let runtime = Arc::new(OriginalRuntime {
            output,
            answers: AtomicBool::new(false),
            declines: 0.into(),
            reads: 0.into(),
            stops: 0.into(),
        });
        Self {
            worker: Worker::new(store, manager, registry, Some(runtime.clone()))
                .with_automatic_stops(false),
            runtime,
            agent: agent.id.clone(),
            _output: send,
        }
    }

    /// Run the check that a hint starts.
    pub(crate) async fn ask(&mut self) {
        let agents = [self.agent.clone()];
        self.worker.ask_now(&agents).await.unwrap();
    }

    /// Run the check of the regular interval.
    pub(crate) async fn sweep(&mut self) {
        self.worker.sweep().await.unwrap();
    }

    pub(crate) fn let_the_runtime_answer(&self) {
        self.runtime.answers.store(true, Ordering::SeqCst);
    }

    pub(crate) fn declines(&self) -> usize {
        self.runtime.declines.load(Ordering::SeqCst)
    }

    /// Calls that would read or request the stop of a running turn.
    pub(crate) fn stop_calls(&self) -> usize {
        self.runtime.reads.load(Ordering::SeqCst) + self.runtime.stops.load(Ordering::SeqCst)
    }
}
