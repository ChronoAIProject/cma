//! Bind the numbered Restart worker to the guarded Store and live registry.
use cma_operation_runner::fenced_timeout::{
    restart_agent_rules::RestartReadyWrite, Outcome, RollbackCause,
};
use cma_operation_runner::receiver::startup_reconnect_conversation_matches;
use cma_sandbox_ops::agent_worker::{
    restart::{run_scoped_restart, RestartPort},
    support::AgentContext,
};
use layer2_core::{
    agent_ownership::OwnershipCoordinator,
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{AgentRestartSource, SandboxStoreError},
        Agent,
    },
};
use layer3_adapter::{
    hosted::{
        with_hosted_attachment_identity, with_numbered_access_tool_request,
        HostedAttachmentIdentity,
    },
    wire::v4::RestartAgentRequest,
    AdapterCapabilities, AdapterError, AgentOpenRequest, ConversationChannel,
    ConversationInputSender, ConversationUpdate, RetainedChoiceRestore, RuntimeHandle,
    RuntimeStatus,
};

use super::AgentWorker;
use crate::{
    sandbox::{
        agent_process_proof::DurableAgentControlReceipt,
        live_agents::{LiveAgentAttachment, LiveAgentRegistryError},
    },
    store::{MongoSandboxStore, PinnedRestartDispatch},
};

struct RestartEffects<'a> {
    worker: &'a AgentWorker,
    store: &'a MongoSandboxStore,
}

impl AgentWorker {
    // formal: core — Supply the same scoped Agent, lease and concrete Restart effects. | cma_sandbox_ops::agent_worker::restart::run_scoped_restart
    pub(super) async fn run_scoped_restart(
        &self,
        store: &MongoSandboxStore,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<Outcome, SandboxStoreError> {
        run_scoped_restart(
            &RestartEffects {
                worker: self,
                store,
            },
            agent,
            lease,
            self.config.open_timeout,
        )
        .await
    }
}

impl RestartPort for RestartEffects<'_> {
    type Dispatch = PinnedRestartDispatch;
    type Receipt = DurableAgentControlReceipt;
    type Attachment = LiveAgentAttachment;
    type ActivationError = LiveAgentRegistryError;

    // formal: no decision — Borrow the configured ownership coordinator.
    fn ownership(&self) -> Option<&OwnershipCoordinator> {
        self.worker.config.ownership.as_deref()
    }

    // formal: blocked — Read the original Restart source under the admitted Agent and lease. | MongoDB | sandbox::agent_worker_tests::sdk_conformance_tests::task_home_tests::restart::owner_stop::owner_restart_publishes_ready_after_sandbox_activity
    async fn source(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<AgentRestartSource, SandboxStoreError> {
        self.store.scoped_restart_source(agent, lease).await
    }

    // formal: blocked — Load the original context and keep the original unavailable error rendering. | Store and provider | restart_attempt::numbered_restart_orders_pin_and_dispatch
    async fn context(&self, agent: &Agent) -> Result<AgentContext, SandboxStoreError> {
        self.worker
            .context(agent)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
    }

    // formal: blocked — Pin the original request and return the request from that same durable record. | MongoDB | restart_attempt::numbered_restart_orders_pin_and_dispatch
    async fn pin(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        request: RestartAgentRequest,
        open: AgentOpenRequest,
    ) -> Result<Option<(Self::Dispatch, RestartAgentRequest)>, SandboxStoreError> {
        Ok(self
            .store
            .pin_scoped_restart_dispatch(agent, lease, request, open)
            .await?
            .map(|dispatch| {
                let request = dispatch.request();
                (dispatch, request)
            }))
    }

    // formal: core — Forward the original lease, cause, context and source to numbered rollback. | cma_sandbox_ops::agent_worker::restart_rollback::reserve_restart_rollback
    async fn reserve_rollback(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        cause: RollbackCause,
        context: &AgentContext,
        source: &AgentRestartSource,
    ) -> Result<Outcome, SandboxStoreError> {
        self.worker
            .reserve_and_run_restart_rollback(
                self.store,
                agent,
                lease,
                cause,
                Some((context, source)),
            )
            .await
    }

    // formal: blocked — Observe status from the original runtime handle. | SandboxAdapter | restart_attempt::restart_runtime_uses_only_a_qualified_original_receiver
    async fn runtime_status(&self, handle: &RuntimeHandle) -> Result<RuntimeStatus, AdapterError> {
        self.worker
            .dependencies
            .adapter
            .runtime_status(handle)
            .await
    }

    // formal: blocked — Use the pinned Restart request and private acknowledgement before attaching its exact conversation. | Adapter futures and private Stop/Restart proof | startup_reconnect_conversation_matches | sandbox::agent_worker_tests::sdk_conformance_tests::task_home_tests::restart::owner_stop::owner_restart_publishes_ready_after_sandbox_activity
    async fn restart_and_attach(
        &self,
        agent: &Agent,
        context: &AgentContext,
        request: &RestartAgentRequest,
        pinned: &Self::Dispatch,
        updates: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> Result<(DurableAgentControlReceipt, ConversationChannel), AdapterError> {
        let adapter = &self.worker.dependencies.adapter;
        let open = &pinned.attachment;
        let stream_id = pinned.stream_id;
        let reply = with_numbered_access_tool_request(
            open.clone(),
            adapter.restart_agent(&context.runtime, request),
        )
        .await?;
        let evidence = DurableAgentControlReceipt::restart(request, reply)?;
        let DurableAgentControlReceipt::Restart {
            provenance,
            response,
        } = &evidence
        else {
            return Err(AdapterError::Rejected(
                "expected Restart acknowledgement".into(),
            ));
        };
        let conversation: &str = response.receipt.reopened.conversation_id.0.as_ref();
        let identity = HostedAttachmentIdentity {
            runtime: context.runtime.clone(),
            slot: response.receipt.reopened.agent_id.clone(),
            authority_fence: response.authority_fence,
            boot_id: provenance.runtime.boot_id.clone(),
            rt_op_id: response.receipt.rt_op_id.clone(),
            conversation_id: response.receipt.reopened.conversation_id.clone(),
            stream_id,
        };
        let mut retained_settings = super::startup_support::retained_attachment_settings(agent);
        retained_settings.reopened_before_attach = true;
        retained_settings.restart_instructions = agent
            .conversation
            .settings
            .as_ref()
            .and_then(|settings| settings.system_prompt.clone());
        let channel = with_hosted_attachment_identity(
            identity,
            adapter.reconnect_agent(
                &context.runtime,
                request.authority_fence,
                open,
                retained_settings,
                conversation,
                updates,
            ),
        )
        .await?;
        if !startup_reconnect_conversation_matches(conversation, channel.conversation_id.as_deref())
        {
            return Err(AdapterError::Rejected(
                "attached Restart conversation changed".into(),
            ));
        }
        Ok((evidence, channel))
    }

    // formal: blocked — Read the original provider capability advertisement. | SandboxAdapter | restart_attempt::numbered_restart_orders_pin_and_dispatch
    fn capabilities(&self) -> AdapterCapabilities {
        self.worker.dependencies.adapter.capabilities()
    }

    // formal: blocked — Stage the original Agent, conversation and channel under the numbered fence. | live registry | sandbox::agent_worker_tests::sdk_conformance_tests::task_home_tests::restart::owner_stop::owner_restart_publishes_ready_after_sandbox_activity
    fn attach(
        &self,
        agent: &Agent,
        source: &AgentRestartSource,
        generation: u64,
        fence: u64,
        input: ConversationInputSender,
        receiver: tokio::sync::mpsc::Receiver<ConversationUpdate>,
    ) -> Result<Self::Attachment, SandboxStoreError> {
        self.worker
            .dependencies
            .registry
            .attach(
                agent.id.clone(),
                source.conversation_id.clone(),
                generation,
                fence,
                agent.capabilities.clone(),
                input,
                receiver,
                self.worker.dependencies.updates.clone(),
            )
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
    }

    // formal: blocked — Publish the same pinned dispatch and private receipt before interpreting the actual write result. | MongoDB transition | restart_ready_action | sandbox::agent_worker_tests::sdk_conformance_tests::task_home_tests::restart::owner_stop::owner_restart_publishes_ready_after_sandbox_activity
    async fn publish_ready(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        pinned: &Self::Dispatch,
        receipt: &Self::Receipt,
        timestamp: &str,
    ) -> Result<RestartReadyWrite, SandboxStoreError> {
        use cma_am_mongo_primitives::guarded::TransitionOutcome;
        let state = self
            .store
            .publish_scoped_restart_ready(agent, lease, pinned, receipt, timestamp)
            .await?;
        Ok(match state {
            TransitionOutcome::Applied => RestartReadyWrite::Applied,
            TransitionOutcome::StaleFence => RestartReadyWrite::StaleFence,
            TransitionOutcome::Superseded => RestartReadyWrite::Superseded,
        })
    }

    // formal: blocked — Activate the exact attachment staged by the existing registry. | live registry | sandbox::agent_worker_tests::sdk_conformance_tests::task_home_tests::restart::owner_stop::owner_restart_publishes_ready_after_sandbox_activity
    fn activate(&self, attachment: &Self::Attachment) -> Result<(), LiveAgentRegistryError> {
        self.worker
            .dependencies
            .registry
            .publish_and_activate(attachment)
    }

    // formal: blocked — Recover the same attachment after a failed local activation. | live registry | sandbox::agent_worker_tests::sdk_conformance_tests::task_home_tests::restart::owner_stop::owner_restart_publishes_ready_after_sandbox_activity
    async fn recover(&self, attachment: &Self::Attachment) {
        self.worker
            .dependencies
            .registry
            .recover_lost_publication(attachment)
            .await;
    }

    // formal: blocked — Release the original staged attachment. | live registry | sandbox::agent_worker_tests::sdk_conformance_tests::task_home_tests::restart::owner_stop::owner_restart_publishes_ready_after_sandbox_activity
    fn release(&self, attachment: &Self::Attachment) {
        self.worker.dependencies.registry.rollback(attachment);
    }

    // formal: blocked — Record the original Restart choices with the same Agent, pin and operation fence. | MongoDB | sandbox::agent_worker_tests::sdk_conformance_tests::task_home_tests::restart::owner_stop::owner_restart_publishes_ready_after_sandbox_activity
    async fn record_choices(
        &self,
        agent: &Agent,
        pinned: &Self::Dispatch,
        fence: u64,
        restored: RetainedChoiceRestore,
    ) {
        self.store
            .record_restart_choices(agent, pinned, fence, restored)
            .await;
    }
}
