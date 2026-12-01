use super::*;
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
        let mut fixture = Fixture::new().await;
        fixture.install_open_fault();
        let h = &fixture.bootstrap.harness;
        let waiting = fixture.bootstrap.admit(None).await;
        fixture.bootstrap.ready().await;
        assert!(h
            .worker
            .run_one(&waiting.id, SystemTime::now())
            .await
            .unwrap());
        let (claimed, now) = fixture.claim(&waiting.id).await;
        assert_eq!(claimed.work.step, AgentWorkStep::AddWorktree);
        let original_runtime = h
            .store
            .get_sandbox(&claimed.sandbox_id)
            .await
            .unwrap()
            .unwrap()
            .runtime
            .unwrap();
        fixture.trace.open_fault.inject(&claimed.id, response_lost);
        *fixture.trace.replace_before_failure.lock().unwrap() = Some(claimed.id.clone());
        *fixture.trace.pending_fault.lock().unwrap() =
            Some((claimed.id.clone(), Fault::KnownAbort));

        let result = h
            .worker
            .execute_claimed_for_test(claimed.clone(), now)
            .await;
        fixture.disable().await;
        let current = h.stored(&claimed.id).await;
        let prepared = fixture.trace.prepared.lock().unwrap().take().unwrap();
        let replacement = h
            .store
            .get_sandbox(&claimed.sandbox_id)
            .await
            .unwrap()
            .unwrap()
            .runtime
            .unwrap();
        let logs = h.store.agent_log(&claimed.id, 0, 100).await.unwrap();
        let sends = fixture.trace.open_fault.sends(&claimed.id);
        fixture.cleanup().await;

        assert!(fixture
            .trace
            .replace_before_failure
            .lock()
            .unwrap()
            .is_none());
        assert_ne!(replacement, original_runtime);
        assert_eq!(sends.len(), 1);
        assert_eq!(sends[0].as_str(), original_runtime.runtime_id);
        assert_eq!(result, Err(SandboxStoreError::Conflict));
        assert_eq!(
            current, prepared,
            "the original native intent must remain pending"
        );
        assert!(!logs.iter().any(|item| matches!(
            item.kind,
            AgentLogKind::WorkStepFailed {
                step: AgentWorkStep::AddWorktree,
                ..
            }
        )));
        assert!(fixture.trace.bodies.load(Ordering::SeqCst) <= 1);
    }
}
