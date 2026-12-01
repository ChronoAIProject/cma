use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::agent_worker_tests::cleanup_scheduling_tests::ScopedDeleteFixture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
    InMemoryHostedBackend,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use layer3_adapter::{AdapterError, RuntimeObservation};

#[derive(Default)]
pub(super) struct OpenFault {
    next: Mutex<Option<(AgentId, bool)>>,
    requests: Mutex<Vec<(RuntimeHandle, AgentId)>>,
    replace_runtime: Mutex<Option<RuntimeReplacement>>,
    original_claim: Mutex<Option<ActiveOpLease>>,
}

struct RuntimeReplacement {
    agent: AgentId,
    database: mongodb::Database,
    store: Arc<MongoSandboxStore>,
}

impl OpenFault {
    pub(super) fn inject(&self, agent: &AgentId, lose_reply: bool) {
        assert!(self
            .next
            .lock()
            .unwrap()
            .replace((agent.clone(), lose_reply))
            .is_none());
    }

    pub(super) fn sends(&self, agent: &AgentId) -> Vec<RuntimeHandle> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, slot)| slot == agent)
            .map(|(handle, _)| handle.clone())
            .collect()
    }
}

pub(super) struct FaultBackend(pub(super) InMemoryHostedBackend, pub(super) Arc<OpenFault>);

#[async_trait::async_trait]
impl HostedBackend for FaultBackend {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.0.provision(request).await
    }

    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.0.adopt(handle, request).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        self.0.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        if let HostedMutation::OpenComplete(open) = request {
            let agent = AgentId(open.request.resources.agent_id.as_str().to_owned());
            self.1
                .requests
                .lock()
                .unwrap()
                .push((handle.clone(), agent.clone()));
            let fault = self
                .1
                .next
                .lock()
                .unwrap()
                .take_if(|(target, _)| *target == agent);
            let replacement = self
                .1
                .replace_runtime
                .lock()
                .unwrap()
                .take_if(|replacement| replacement.agent == agent);
            if let Some(replacement) = replacement {
                let row = replacement
                    .database
                    .collection::<Document>("agents")
                    .find_one(doc! {"_id": agent.as_str()})
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    row.get_document("startup_open_payload").unwrap(),
                    &mongodb::bson::serialize_to_document(&open.request).unwrap()
                );
                let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
                    row.get_document("op_lease").unwrap().clone(),
                )
                .unwrap();
                assert_eq!(lease.op_kind, MajorOpKind::StartAgent);
                assert_eq!(lease.op_fence, open.authority_fence);
                assert_eq!(
                    open.request.rt_op_id,
                    lease
                        .effect_keys(agent.as_str())
                        .supervisor_operation_key("open_agent_complete")
                        .as_str()
                );
                *self.1.original_claim.lock().unwrap() = Some(lease);
                intervene(
                    &replacement.store,
                    Intervention {
                        agent: agent.clone(),
                        write: InterveningWrite::Runtime,
                    },
                )
                .await;
            }
            match fault {
                Some((_, true)) => self
                    .0
                    .lose_next_lifecycle_response(handle, &open.request.rt_op_id),
                Some((_, false)) => {
                    return Err(AdapterError::Rejected(
                        "synthetic native Open refusal".into(),
                    ))
                }
                None => {}
            }
        }
        self.0.exchange_mutation(handle, request).await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.0.teardown(handle).await
    }

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &layer3_adapter::AgentSlot,
        fence: u64,
        conversation_id: &str,
        cwd: &str,
        settings: HostedAgentOpenSettings,
        updates: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        self.0
            .attach_agent(handle, slot, fence, conversation_id, cwd, settings, updates)
            .await
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn native_failure_refuses_replacement_before_first_publication() {
    for response_lost in [false, true] {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("a disposable replica set is required");
        let client = Client::with_uri_str(&uri).await.unwrap();
        let trace = Arc::new(OpenFault::default());
        let backend_trace = trace.clone();
        let fixture = ScopedDeleteFixture::with_client(
            client,
            Some(Box::new(move |backend| {
                Arc::new(FaultBackend(backend, backend_trace))
            })),
        )
        .await;
        let h = &fixture.harness;
        let admitted = h.admit("startup-replacement", Vec::new()).await;
        let candidate = fixture.candidate(&admitted.id).await;
        let original_runtime = h
            .store
            .get_sandbox(&admitted.sandbox_id)
            .await
            .unwrap()
            .unwrap()
            .runtime
            .unwrap();
        trace.inject(&admitted.id, response_lost);
        *trace.replace_runtime.lock().unwrap() = Some(RuntimeReplacement {
            agent: admitted.id.clone(),
            database: fixture.database.clone(),
            store: h.store.clone(),
        });

        let outcome = fixture.try_run(&candidate).await;
        let current = h.stored(&admitted.id).await;
        let row = fixture.row(&admitted.id).await;
        let original_claim = trace.original_claim.lock().unwrap().take().unwrap();
        let retained_claim = fixture.lease(&admitted.id).await;
        let replacement = h
            .store
            .get_sandbox(&admitted.sandbox_id)
            .await
            .unwrap()
            .unwrap()
            .runtime
            .unwrap();
        let logs = h.store.agent_log(&admitted.id, 0, 100).await.unwrap();
        let sends = trace.sends(&admitted.id);
        fixture.database.drop().await.unwrap();

        assert!(matches!(outcome, Ok(ScheduleOutcome::Idle)));
        assert_ne!(replacement, original_runtime);
        assert_eq!(sends.len(), 1);
        assert_eq!(sends[0].as_str(), original_runtime.runtime_id);
        assert_eq!(retained_claim.op_id, original_claim.op_id);
        assert_eq!(retained_claim.op_fence, original_claim.op_fence);
        assert_eq!(current.status, AgentStatus::Starting);
        assert!(current.failure.is_none());
        assert!(row.get_document("startup_failure_receipt").is_err());
        let open = row.get_document("startup_open_payload").unwrap();
        assert_eq!(
            open.get_str("rt_op_id").unwrap(),
            original_claim
                .effect_keys(admitted.id.as_str())
                .supervisor_operation_key("open_agent_complete")
                .as_str()
        );
        assert!(!logs
            .iter()
            .any(|item| item.kind.initial_preparation_failure().is_some()));
    }
}
