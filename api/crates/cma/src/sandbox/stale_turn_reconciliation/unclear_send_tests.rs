//! Drive the production check over one send whose result is open.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use layer2_core::agent_ownership::Authority;
use layer2_core::sandbox::{Agent, DurableAgentUpdateRecorder};
use layer3_adapter::stale_turn::{
    SealedOutput, StaleTurnEvidence, StaleTurnSeal, StaleTurnTarget, SEAL_VERSION,
    UNWRITTEN_VERSION,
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

/// The original runtime. It answers "never received" once it is allowed to,
/// and reports the end of a turn once it has ended one.
struct OriginalRuntime {
    output: RuntimeOutputSource,
    answers: AtomicBool,
    declines: AtomicUsize,
    /// When the last question arrived.
    asked_at: Mutex<Option<String>>,
    reads: AtomicUsize,
    stops: AtomicUsize,
    /// The Stop and the last output of the turn that it has ended.
    ended: Mutex<Option<(String, RuntimeOutputSource)>>,
    detach_on_proof: Mutex<Option<(Arc<LiveAgentRegistry>, Arc<Authority>)>>,
}

impl OriginalRuntime {
    fn calls(&self) -> (usize, usize) {
        let stops = self.reads.load(Ordering::SeqCst) + self.stops.load(Ordering::SeqCst);
        (self.declines.load(Ordering::SeqCst), stops)
    }

    fn return_proof(&self, evidence: StaleTurnEvidence) -> StaleTurnEvidence {
        let detach = self.detach_on_proof.lock().unwrap().take();
        if let Some((registry, owner)) = detach {
            registry.detach_owner(&owner.token);
        }
        evidence
    }
}

#[async_trait::async_trait]
impl StaleTurnProducer for OriginalRuntime {
    async fn decline_unwritten(
        &self,
        request: &StaleTurnStopRequest,
        _: usize,
    ) -> Result<StaleTurnEvidence, StaleTurnHold> {
        self.declines.fetch_add(1, Ordering::SeqCst);
        *self.asked_at.lock().unwrap() = Some(layer2_core::now_rfc3339());
        if !self.answers.load(Ordering::SeqCst) {
            return Err(StaleTurnHold::Unconfirmed);
        }
        Ok(self.return_proof(StaleTurnEvidence {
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
        }))
    }

    async fn observe_stale_turn_seal(
        &self,
        target: &StaleTurnTarget,
        _: usize,
    ) -> Result<StaleTurnEvidence, StaleTurnHold> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let ended = self.ended.lock().unwrap().clone();
        let (stop_receipt_id, source) = ended.ok_or(StaleTurnHold::Unconfirmed)?;
        Ok(self.return_proof(StaleTurnEvidence {
            seal: StaleTurnSeal {
                version: SEAL_VERSION,
                prompt_id: target.prompt().as_str().to_owned(),
                target: target.clone(),
                stop_receipt_id,
                output: SealedOutput::Through { source },
            },
            bytes_read: 1,
        }))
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
        input: ConversationInputSender,
        automatic_stops: bool,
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
                        input,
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
            asked_at: Mutex::default(),
            reads: 0.into(),
            stops: 0.into(),
            ended: Mutex::default(),
            detach_on_proof: Mutex::default(),
        });
        Self {
            worker: Worker::new(store, manager, registry, Some(runtime.clone()))
                .with_automatic_stops(automatic_stops),
            runtime,
            agent: agent.id.clone(),
            _output: send,
        }
    }

    /// The registry that the command worker sends through and reports to.
    pub(crate) fn registry(&self) -> Arc<LiveAgentRegistry> {
        self.worker.checks.registry.clone()
    }

    /// Wait for the hint of a lost send and run the check that it starts.
    pub(crate) async fn ask_when_reported(&mut self) {
        let reported = self.worker.checks.registry.unclear_sends.take();
        let agents = tokio::time::timeout(Duration::from_secs(5), reported)
            .await
            .expect("no send without a result was reported");
        assert_eq!(agents, [self.agent.clone()]);
        self.worker.ask_now(&agents).await.unwrap();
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

    /// Run the check that a hint starts, at this time.
    pub(crate) async fn check_at(&mut self, now: DateTime) {
        let mut position = OwnedPosition::default();
        let lane = position.next_lane();
        let agents = [self.agent.clone()];
        let store = &self.worker.checks.store;
        let page = store.owned_page(&agents, &position, lane).await.unwrap();
        self.worker.observe_page(&page.rows, now).await.unwrap();
    }

    /// Where the next check goes on in the log of an open turn.
    pub(crate) fn reads_on_from(&self) -> Option<u64> {
        let (reading, _) = self.worker.visits.readings.values().next()?;
        let page = reading.next_page(None, i64::MAX as u64).unwrap();
        Some(u64::try_from(page.first).unwrap())
    }

    pub(crate) fn let_the_runtime_answer(&self) {
        self.runtime.answers.store(true, Ordering::SeqCst);
    }

    pub(crate) fn detach_recorder_when_the_runtime_answers(&self, owner: Arc<Authority>) {
        *self.runtime.detach_on_proof.lock().unwrap() = Some((self.registry(), owner));
    }

    /// The runtime has ended the turn of this message after this output.
    pub(crate) fn end_the_turn(&self, message: &AdmittedAgentCommand, output: RuntimeOutputSource) {
        let stop = stop_operation_key(message).unwrap().to_string();
        *self.runtime.ended.lock().unwrap() = Some((stop, output));
    }

    /// How often the runtime was asked, and how often a stop was read or requested.
    pub(crate) fn calls(&self) -> (usize, usize) {
        self.runtime.calls()
    }

    /// Why the last checks left their turns open.
    pub(crate) fn holds(&self) -> Vec<&'static str> {
        self.worker
            .checks
            .reported
            .values()
            .map(|(reason, _)| *reason)
            .collect()
    }

    /// The last check read more than an ordinary one and less than three.
    pub(crate) fn assert_rests_for_one_round(&self) {
        let now = Instant::now();
        let rests: Vec<_> = self
            .worker
            .visits
            .resting
            .values()
            .map(|until| *until - now)
            .collect();
        assert_eq!(rests.len(), 1);
        assert!(rests[0] > ROUND / 2 && rests[0] <= ROUND, "{rests:?}");
    }

    /// Let the time of every rest pass.
    pub(crate) fn end_rest(&mut self) {
        for until in self.worker.visits.resting.values_mut() {
            *until = Instant::now();
        }
    }

    /// Hand the check to the loop that production runs.
    pub(crate) fn start(self) -> RunningCheck {
        let (shutdown, stopped) = watch::channel(false);
        let activity = worker_supervision::Workers::new().get(NAME);
        RunningCheck {
            task: self.worker.spawn(stopped, activity),
            shutdown,
            runtime: self.runtime,
            _output: self._output,
        }
    }
}

/// The production loop with its own hints and its own interval.
pub(crate) struct RunningCheck {
    task: JoinHandle<()>,
    shutdown: watch::Sender<bool>,
    runtime: Arc<OriginalRuntime>,
    _output: tokio::sync::mpsc::Sender<ConversationUpdate>,
}

impl RunningCheck {
    pub(crate) fn calls(&self) -> (usize, usize) {
        self.runtime.calls()
    }

    pub(crate) fn let_the_runtime_answer(&self) {
        self.runtime.answers.store(true, Ordering::SeqCst);
    }

    pub(crate) async fn until_asked(&self, times: usize) {
        let asked = async {
            while self.calls().0 < times {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(90), asked)
            .await
            .expect("the runtime was not asked in time");
    }

    pub(crate) fn asked_at(&self) -> Option<String> {
        self.runtime.asked_at.lock().unwrap().clone()
    }

    pub(crate) async fn stop(self) {
        self.shutdown.send(true).unwrap();
        self.task.await.unwrap();
    }
}
