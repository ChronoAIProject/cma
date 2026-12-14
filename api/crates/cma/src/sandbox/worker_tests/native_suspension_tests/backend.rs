//! A provider object keeps its handle while in-memory runtime Pods come and go.
use super::*;
mod hosted;
mod numbered_transition;
mod recovery;
mod reopen_fixture;
mod retained_policy;
mod retirement;
mod typed_mutations;
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::{AgentSlot, ConversationChannel, ConversationUpdate, RuntimeObservation};
pub(super) use retirement::RetirementProbePause;
use std::collections::BTreeSet;

type ReopenedConversation = (RuntimeHandle, AgentSlot, String);

#[derive(Clone)]
struct Row {
    request: ProviderSandboxRequest,
    pod: Option<RuntimeHandle>,
    observation: RuntimeObservation,
}

#[derive(Clone, Default)]
pub(in crate::sandbox::worker_tests) struct NativeBackend {
    pub(super) retirement_records: Arc<super::retirement_case6::records::FixtureRecords>,
    pub retirement_receiver_url: Arc<Mutex<Option<String>>>,
    pub retirement_incarnation: Arc<AtomicUsize>,
    pub(super) retirement_probe_pause: Arc<Mutex<Option<Arc<RetirementProbePause>>>>,
    inner: InMemoryHostedBackend,
    pub pools: Option<Arc<super::super::native_pool_tests::Pools>>,
    row: Arc<tokio::sync::Mutex<Option<Row>>>,
    pub gc_credentials: Arc<Mutex<Option<Arc<MemoryCredentials>>>>,
    pub home_destroyed: Arc<AtomicBool>,
    pub lose_suspend: Arc<AtomicBool>,
    pub lose_resume: Arc<AtomicBool>,
    pub lose_resume_pod_authority: Arc<AtomicBool>,
    pub lose_delete: Arc<AtomicBool>,
    pub reject_reopen: Arc<AtomicBool>,
    pub fail_reopen_transiently: Arc<AtomicBool>,
    pub(super) reopen_output: Arc<reopen_fixture::StartupOutput>,
    reopened_conversations: Arc<Mutex<BTreeSet<ReopenedConversation>>>,
    reopen_reply_pause: Arc<Mutex<Option<typed_mutations::ReopenReplyPause>>>,
    pub(super) resume_dispatch_pause: Arc<Mutex<Option<Arc<RetirementProbePause>>>>,
    pub(super) adoption_pause: Arc<Mutex<Option<Arc<RetirementProbePause>>>>,
    pub hold_reopen: Arc<AtomicBool>,
    pub reopen_entered: Arc<Notify>,
    pub reopen_release: Arc<Notify>,
    pub hold_delete: Arc<AtomicBool>,
    pub reject_credential: Arc<AtomicBool>,
    pub fail_credential_transiently: Arc<AtomicBool>,
    pub credential_delivery_attempts: Arc<AtomicUsize>,
    pub recovery_plan: Arc<Mutex<serde_json::Value>>,
    pub recovery_code: Arc<Mutex<Option<&'static str>>>,
    pub recovery_response: Arc<Mutex<Option<Vec<u8>>>>,
    pub replace_after_history: Arc<AtomicBool>,
    pub fail_close_transiently: Arc<AtomicBool>,
    pub fail_retirement_status_preflight: Arc<AtomicBool>,
    pub status_override: Arc<Mutex<Option<layer3_adapter::RuntimeStatus>>>,
    pub(super) retained_home_owner:
        Arc<std::sync::OnceLock<layer3_adapter::owner_protocol::SandboxTransportOwner>>,
    pub close_transport:
        Arc<Mutex<Option<Arc<layer3_adapter::hosted::ProviderHostedControlTransport>>>>,
    pub inspection_transport:
        Arc<Mutex<Option<Arc<layer3_adapter::hosted::ProviderHostedControlTransport>>>>,
    pub deny_inventory: Arc<AtomicBool>,
    pub deny_teardown: Arc<AtomicBool>,
    pub hold_finality: Arc<AtomicBool>,
    /// Dispatch cold Creates through the journaled allocation path.
    pub journaled_create: Arc<AtomicBool>,
    /// Report Create allocation finality once the test releases it.
    pub create_finality: Arc<AtomicBool>,
    pub retirement_home: Arc<Mutex<Option<Arc<dyn layer3_adapter::HomeVolumeStore>>>>,
    pub retirement_client:
        Arc<Mutex<Option<Arc<layer3_adapter::agent_sandbox::AgentSandboxClient>>>>,
    pub timeout_inventory: Arc<AtomicBool>,
    pub nonexecuting: Arc<AtomicBool>,
    pub(super) nonexecuting_inspection_pause: Arc<Mutex<Option<Arc<RetirementProbePause>>>>,
    pub proof_revision: Arc<AtomicU64>,
    numbered_permits: Arc<
        Mutex<
            BTreeMap<
                String,
                (
                    layer3_adapter::RuntimeTransitionPermit,
                    ProviderSandboxRequest,
                ),
            >,
        >,
    >,
    pub change_before_suspend: Arc<AtomicBool>,
    pub run_before_suspend: Arc<AtomicBool>,
    pub interrupted_workspace: Arc<AtomicBool>,
    pub discard_workspace: Arc<AtomicBool>,
    pub workspace_initialization_requests:
        Arc<Mutex<Vec<layer3_adapter::wire::v4::InitializeWorkspaceRequest>>>,
    pub calls: ActionLog,
    pub adoptions: Arc<AtomicUsize>,
    pub inputs: Arc<Mutex<Vec<layer3_adapter::ConversationInput>>>,
    pub inspected_generations: Arc<Mutex<Vec<u64>>>,
}

impl NativeBackend {
    pub fn new(inner: InMemoryHostedBackend) -> Self {
        Self {
            inner,
            ..Self::default()
        }
    }
    pub async fn snapshot(&self) -> layer3_adapter::hosted::InMemoryRuntimeSnapshot {
        let row = self.row.lock().await;
        self.inner
            .snapshot(row.as_ref().unwrap().pod.as_ref().unwrap())
            .await
            .unwrap()
    }
    pub async fn request(&self) -> ProviderSandboxRequest {
        self.row.lock().await.as_ref().unwrap().request.clone()
    }
    pub(in crate::sandbox::worker_tests) async fn pod(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        let rows = self.row.lock().await;
        let row = rows.as_ref().ok_or_else(absent)?;
        assert_eq!(row.observation.handle, *handle);
        row.pod.clone().ok_or_else(absent)
    }
}
fn absent() -> layer3_adapter::AdapterError {
    layer3_adapter::AdapterError::Unavailable("fixture Pod is absent".into())
}
