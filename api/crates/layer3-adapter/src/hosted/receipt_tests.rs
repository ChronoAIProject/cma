use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use super::hosted_control_transport::{HostedMutation, HostedMutationReceipt};
use super::{HostedAgentOpenSettings, HostedBackend, InMemoryHostedBackend};
use crate::codex::{CodexAdapter, CodexSandboxSpec};
use crate::provider::ProviderSandboxRequest;
use crate::wire::{v4::*, FencedRequest, RequestFrame, ResponseFrame};
use crate::{
    AdapterError, AgentOpenRequest, AgentSlot, ConversationChannel, ConversationUpdate,
    RuntimeCredential, RuntimeHandle, RuntimeOptions, SandboxAdapter, SandboxSpec, WorkspaceSource,
};

#[path = "reconnect_tests.rs"]
mod reconnect_tests;

#[path = "tool_confirmation_adapter_tests.rs"]
mod tool_confirmation_tests;

#[derive(Clone, Copy)]
enum Corruption {
    WorkspacePath,
    WorkspaceCommit,
    SetupHash,
    Credential,
    WorktreePath,
    AgentHomePath,
    OpenConversation,
    OpenOperation,
    StopSlot,
    PurgeSlot,
    RemovalIdentity,
    RestoreIdentity,
    RestoreOutcome,
    AuthorityFence,
}

#[derive(Clone, Default)]
struct CorruptingBackend {
    inner: InMemoryHostedBackend,
    next: Arc<Mutex<Option<Corruption>>>,
    lost_reply: Arc<Mutex<bool>>,
    mutations: Arc<Mutex<Vec<HostedMutation>>>,
    attachments: Arc<Mutex<Vec<(u64, String)>>>,
    attach_error: Arc<Mutex<Option<AdapterError>>>,
    opened_access: Arc<Mutex<Option<super::HostedAccessToolBinding>>>,
}

#[async_trait::async_trait]
impl HostedBackend for CorruptingBackend {
    async fn provision(&self, request: ProviderSandboxRequest) -> crate::Result<RuntimeHandle> {
        self.inner.provision(request).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> crate::Result<ResponseFrame> {
        self.inner.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> crate::Result<HostedMutationReceipt> {
        use HostedMutationReceipt as Reply;
        self.mutations.lock().unwrap().push(request.clone());
        let mut receipt = self.inner.exchange_mutation(handle, request).await?;
        if std::mem::take(&mut *self.lost_reply.lock().unwrap()) {
            return Err(AdapterError::Unavailable("runtime reply lost".into()));
        }
        if let Some(corruption) = self.next.lock().unwrap().take() {
            match (corruption, &mut receipt) {
                (Corruption::WorkspacePath, Reply::Bootstrap(reply)) => {
                    reply.receipt.default_workspace.path.push_str("-other");
                }
                (Corruption::WorkspaceCommit, Reply::InitializeWorkspace(reply)) => {
                    reply.receipt.workspace.resolved_commit = "A".repeat(64);
                }
                (Corruption::SetupHash, Reply::InitializeWorkspace(reply)) => {
                    reply.receipt.setup_commands[0].stdout_sha256 = "A".repeat(64);
                }
                (Corruption::Credential, Reply::RotateCredential(reply)) => {
                    reply.receipt.installed = false;
                }
                (Corruption::WorktreePath, Reply::OpenComplete(reply)) => {
                    reply.receipt.resources.worktree_path.push_str("-other");
                }
                (Corruption::AgentHomePath, Reply::OpenComplete(reply)) => {
                    reply.receipt.resources.home.push_str("-other");
                }
                (Corruption::OpenConversation, Reply::OpenComplete(reply)) => {
                    reply.receipt.conversation_id = crate::ConversationId::new("\ninvalid");
                }
                (Corruption::OpenOperation, Reply::OpenComplete(reply)) => {
                    reply.receipt.rt_op_id = operation_id("different-open");
                }
                (Corruption::StopSlot, Reply::Stop(reply)) => {
                    reply.receipt.slot = AgentSlot::new("other");
                }
                (Corruption::PurgeSlot, Reply::PurgeSlot(reply)) => {
                    reply.receipt.slot = AgentSlot::new("other");
                }
                (Corruption::RemovalIdentity, Reply::RemoveWorkspace(reply)) => {
                    reply.receipt.workspace_id.push_str("-other");
                }
                (Corruption::RestoreIdentity, Reply::RestoreAndReopen(reply)) => {
                    reply.receipt.rt_op_id = operation_id("unrelated-restore");
                }
                (Corruption::RestoreOutcome, Reply::RestoreAndReopen(reply)) => {
                    reply
                        .receipt
                        .agents
                        .push(AgentReopenOutcome::Reopened(Reopened {
                            agent_id: AgentSlot::new("other"),
                            conversation_id: crate::ConversationId::new("other-conversation"),
                        }));
                }
                (Corruption::AuthorityFence, Reply::OpenComplete(reply)) => {
                    reply.authority_fence += 1;
                }
                _ => panic!("corruption did not match runtime mutation"),
            }
        }
        Ok(receipt)
    }

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
        fence: u64,
        conversation: &str,
        cwd: &str,
        settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> crate::Result<ConversationChannel> {
        self.attachments
            .lock()
            .unwrap()
            .push((fence, conversation.into()));
        *self.opened_access.lock().unwrap() = settings.access_tool.clone();
        if let Some(error) = self.attach_error.lock().unwrap().take() {
            return Err(error);
        }
        self.inner
            .attach_agent(handle, slot, fence, conversation, cwd, settings, updates)
            .await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> crate::Result<()> {
        self.inner.teardown(handle).await
    }
}

fn rejected<T>(result: crate::Result<T>) {
    assert!(matches!(result, Err(AdapterError::Rejected(_))));
}

fn unavailable<T>(result: crate::Result<T>) {
    assert!(matches!(result, Err(AdapterError::Unavailable(_))));
}

fn operation_id(name: &str) -> String {
    format!("{:x}", Sha256::digest(name.as_bytes()))
}

fn workspace(id: &str, name: &str) -> WorkspacePlan {
    WorkspacePlan {
        workspace_id: id.into(),
        name: name.into(),
        source: WorkspaceSource::Init,
        clone_depth: 1,
        repository_connection_id: None,
    }
}

fn commands() -> CommandPlan {
    CommandPlan {
        commands: vec!["true".into()],
        timeout_seconds: 10,
        total_timeout_seconds: 10,
        output_limit_bytes: 1024,
    }
}

fn credential() -> CredentialPlan {
    CredentialPlan {
        value: RuntimeCredential::new("fixture-runtime-credential"),
        custody_generation: Some(1),
        github_route: None,
    }
}

fn envelope<T>(
    receiver: &RuntimeIdentity,
    fence: u64,
    workspace_id: Option<&str>,
    payload: T,
) -> FencedRequest<T> {
    FencedRequest::new_v4(
        fence,
        payload,
        MutationProvenance {
            originating_fence: fence,
            runtime: receiver.clone(),
            workspace_id: workspace_id.map(str::to_owned),
        },
    )
}

async fn corrupting_fixture() -> (
    CorruptingBackend,
    CodexAdapter,
    RuntimeHandle,
    RuntimeIdentity,
) {
    let (_, inner, handle, receiver) = super::memory::lifecycle_tests::fixture().await;
    let backend = CorruptingBackend {
        inner,
        ..Default::default()
    };
    let adapter = CodexAdapter::with_backend(backend.clone(), CodexSandboxSpec::default());
    let adopted = adapter
        .provision(&SandboxSpec {
            sandbox_id: receiver.sandbox_id.clone(),
            ..SandboxSpec::default()
        })
        .await
        .unwrap();
    assert_eq!(adopted, handle);
    (backend, adapter, handle, receiver)
}

fn bootstrap_request(receiver: &RuntimeIdentity) -> BootstrapRuntimeRequest {
    envelope(
        receiver,
        1,
        None,
        BootstrapRuntimePayload {
            rt_op_id: operation_id("bootstrap"),
            credential: credential(),
            install: commands(),
            default_workspace: workspace("workspace-id", "main"),
        },
    )
}

pub(super) fn open_request(receiver: &RuntimeIdentity) -> OpenAgentCompleteRequest {
    super::memory::lifecycle_tests::open_request(receiver, "agent-1")
}

pub(super) fn attachment(receipt: &OpenAgentCompleteReceipt) -> AgentOpenRequest {
    AgentOpenRequest::new(
        receipt.rt_op_id.clone(),
        RuntimeOptions {
            slot: receipt.resources.agent_id.clone(),
            working_directory: receipt.resources.worktree_path.clone(),
            home_directory: receipt.resources.home.clone(),
            ..RuntimeOptions::default()
        },
        None,
    )
}

#[tokio::test]
async fn hosted_adapter_rejects_semantically_corrupt_runtime_receipts() {
    let (backend, adapter, handle, receiver) = corrupting_fixture().await;
    let bootstrap = bootstrap_request(&receiver);

    *backend.next.lock().unwrap() = Some(Corruption::WorkspacePath);
    rejected(adapter.bootstrap_runtime(&handle, &bootstrap).await);
    adapter
        .bootstrap_runtime(&handle, &bootstrap)
        .await
        .unwrap();

    let initialize = envelope(
        &receiver,
        1,
        None,
        InitializeWorkspacePayload {
            rt_op_id: operation_id("initialize"),
            workspace: workspace("secondary-id", "secondary"),
            setup: commands(),
        },
    );
    for corruption in [Corruption::WorkspaceCommit, Corruption::SetupHash] {
        *backend.next.lock().unwrap() = Some(corruption);
        rejected(adapter.initialize_workspace(&handle, &initialize).await);
    }
    adapter
        .initialize_workspace(&handle, &initialize)
        .await
        .unwrap();

    let rotate = envelope(
        &receiver,
        1,
        None,
        RotateCredentialPayload {
            rt_op_id: operation_id("credential"),
            credential: CredentialPlan {
                custody_generation: Some(2),
                ..credential()
            },
        },
    );
    *backend.next.lock().unwrap() = Some(Corruption::Credential);
    rejected(adapter.rotate_credential(&handle, &rotate).await);
    adapter.rotate_credential(&handle, &rotate).await.unwrap();

    let open = open_request(&receiver);
    for corruption in [
        Corruption::WorktreePath,
        Corruption::AgentHomePath,
        Corruption::OpenConversation,
    ] {
        *backend.next.lock().unwrap() = Some(corruption);
        rejected(adapter.open_agent_complete(&handle, &open).await);
    }
    adapter.open_agent_complete(&handle, &open).await.unwrap();

    let slot = open.request.resources.agent_id.clone();
    let stop = envelope(
        &receiver,
        1,
        Some("workspace-id"),
        StopAgentPayload {
            rt_op_id: operation_id("stop"),
            slot: slot.clone(),
        },
    );
    *backend.next.lock().unwrap() = Some(Corruption::StopSlot);
    rejected(adapter.stop_agent(&handle, &stop).await);
    adapter.stop_agent(&handle, &stop).await.unwrap();
    let stopped = backend.inner.snapshot(&handle).await.unwrap();
    assert!(stopped.homes.contains_key(&slot));
    assert!(!stopped.agents.contains_key(&slot));

    let purge = envelope(
        &receiver,
        1,
        Some("workspace-id"),
        PurgeAgentSlotPayload {
            rt_op_id: operation_id("purge"),
            slot: slot.clone(),
            worktree: Some(open.request.resources.worktree),
        },
    );
    *backend.next.lock().unwrap() = Some(Corruption::PurgeSlot);
    rejected(adapter.purge_agent_slot(&handle, &purge).await);
    adapter.purge_agent_slot(&handle, &purge).await.unwrap();
    let purged = backend.inner.snapshot(&handle).await.unwrap();
    assert!(!purged.homes.contains_key(&slot));
    assert!(purged.worktrees.is_empty());

    let remove = envelope(
        &receiver,
        1,
        None,
        RemoveWorkspacePayload {
            rt_op_id: operation_id("remove"),
            workspace_id: "secondary-id".into(),
            name: "secondary".into(),
            agent_slots: vec![],
        },
    );
    *backend.next.lock().unwrap() = Some(Corruption::RemovalIdentity);
    rejected(adapter.remove_workspace(&handle, &remove).await);
    adapter.remove_workspace(&handle, &remove).await.unwrap();

    let restore = envelope(
        &receiver,
        2,
        None,
        RestoreAndReopenBatchPayload {
            rt_op_id: operation_id("restore"),
            credential: rotate.request.credential,
            pending_dir_tombstones: vec![],
            agents: vec![],
        },
    );
    for corruption in [Corruption::RestoreIdentity, Corruption::RestoreOutcome] {
        *backend.next.lock().unwrap() = Some(corruption);
        rejected(adapter.restore_and_reopen_batch(&handle, &restore).await);
    }
    let receipt = adapter
        .restore_and_reopen_batch(&handle, &restore)
        .await
        .unwrap();
    assert_eq!(receipt.receipt.rt_op_id, restore.request.rt_op_id);
    assert!(receipt.receipt.agents.is_empty());
}

#[tokio::test]
async fn higher_fence_retries_recover_lost_mutation_responses_without_duplicate_effects() {
    let (backend, adapter, handle, receiver) = corrupting_fixture().await;
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver))
        .await
        .unwrap();
    let mut open = open_request(&receiver);
    *backend.lost_reply.lock().unwrap() = true;
    unavailable(adapter.open_agent_complete(&handle, &open).await);
    let published = backend.inner.snapshot(&handle).await.unwrap();

    open.authority_fence = 2;
    let receipt = adapter.open_agent_complete(&handle, &open).await.unwrap();
    assert_eq!(receipt.authority_fence, 2);
    assert_eq!(receipt.receipt.rt_op_id, open.request.rt_op_id);
    assert_eq!(
        published.agents[&open.request.resources.agent_id],
        receipt.receipt.conversation_id
    );
    assert_eq!(published.agents.len(), 1);
    assert_eq!(published.worktrees.len(), 1);
    assert_eq!(published.homes.len(), 1);
    assert_eq!(backend.inner.snapshot(&handle).await.unwrap(), published);

    open.authority_fence = 1;
    assert_eq!(
        adapter.open_agent_complete(&handle, &open).await,
        Err(AdapterError::StaleFence { current_fence: 2 })
    );
    open.authority_fence = 2;
    open.request.launch.args.push("changed".into());
    assert!(matches!(
        adapter.open_agent_complete(&handle, &open).await,
        Err(AdapterError::OperationIdentityConflict(_))
    ));
    assert_eq!(backend.inner.snapshot(&handle).await.unwrap(), published);
}

#[tokio::test]
async fn reconnect_keeps_the_durable_open_identity_and_only_attaches() {
    let (backend, adapter, handle, receiver) = corrupting_fixture().await;
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver))
        .await
        .unwrap();
    let opened = adapter
        .open_agent_complete(&handle, &open_request(&receiver))
        .await
        .unwrap();
    let original = backend.inner.snapshot(&handle).await.unwrap();
    let request = attachment(&opened.receipt);
    let conversation: &str = opened.receipt.conversation_id.0.as_ref();
    let (updates, _receiver) = mpsc::channel(1);
    let channel = adapter
        .reconnect_agent(
            &handle,
            2,
            &request,
            (&request.options).into(),
            conversation,
            updates,
        )
        .await
        .unwrap();
    assert_eq!(channel.conversation_id.as_deref(), Some(conversation));
    for invalid in ["", " ", "conversation\n", "other-conversation"] {
        let (updates, _receiver) = mpsc::channel(1);
        rejected(
            adapter
                .reconnect_agent(
                    &handle,
                    3,
                    &request,
                    (&request.options).into(),
                    invalid,
                    updates,
                )
                .await,
        );
    }
    assert!(request.resume_conversation.is_none());
    assert!(request.has_valid_sha256());
    assert_eq!(backend.mutations.lock().unwrap().len(), 2);
    assert_eq!(backend.inner.snapshot(&handle).await.unwrap(), original);
}

#[tokio::test]
async fn corrupt_outer_fences_are_rejected_and_higher_retries_do_not_repeat_effects() {
    let (backend, adapter, handle, receiver) = corrupting_fixture().await;
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver))
        .await
        .unwrap();
    let mut open = open_request(&receiver);
    *backend.next.lock().unwrap() = Some(Corruption::AuthorityFence);
    rejected(adapter.open_agent_complete(&handle, &open).await);
    let published = backend.inner.snapshot(&handle).await.unwrap();

    open.authority_fence = 2;
    let receipt = adapter.open_agent_complete(&handle, &open).await.unwrap();
    assert_eq!(receipt.authority_fence, 2);
    assert_eq!(backend.inner.snapshot(&handle).await.unwrap(), published);
}

#[tokio::test]
async fn mutation_authority_refuses_before_dispatch() {
    let (backend, adapter, handle, receiver) = corrupting_fixture().await;
    let original = open_request(&receiver);
    let unknown = RuntimeHandle::new("unknown-fixture-runtime");

    let mut request = original.clone();
    request.provenance = None;
    assert_eq!(
        adapter
            .open_agent_complete(&unknown, &request)
            .await
            .unwrap_err(),
        AdapterError::Rejected("runtime mutation requires receiver provenance".into()),
    );

    for fence in [0, original.authority_fence + 1] {
        let mut request = original.clone();
        request.provenance.as_mut().unwrap().originating_fence = fence;
        assert_eq!(
            adapter
                .open_agent_complete(&unknown, &request)
                .await
                .unwrap_err(),
            AdapterError::Rejected("invalid runtime mutation authority".into()),
        );
    }
    assert!(matches!(
        adapter.open_agent_complete(&unknown, &original).await,
        Err(AdapterError::Unavailable(_)),
    ));

    let mut wrong_sandbox = original.clone();
    wrong_sandbox
        .provenance
        .as_mut()
        .unwrap()
        .runtime
        .sandbox_id = "another-sandbox".into();
    let mut wrong_generation = original;
    wrong_generation
        .provenance
        .as_mut()
        .unwrap()
        .runtime
        .generation += 1;
    for request in [wrong_sandbox, wrong_generation] {
        assert_eq!(
            adapter
                .open_agent_complete(&handle, &request)
                .await
                .unwrap_err(),
            AdapterError::AccessRevoked,
        );
    }
    assert!(backend.mutations.lock().unwrap().is_empty());
}

#[tokio::test]
async fn mutation_receipt_rejects_changed_fence_or_operation() {
    let (backend, adapter, handle, receiver) = corrupting_fixture().await;
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver))
        .await
        .unwrap();
    let request = open_request(&receiver);

    for corruption in [Corruption::AuthorityFence, Corruption::OpenOperation] {
        *backend.next.lock().unwrap() = Some(corruption);
        assert_eq!(
            adapter
                .open_agent_complete(&handle, &request)
                .await
                .unwrap_err(),
            AdapterError::Rejected(
                "runtime receipt changed mutation authority or operation identity".into(),
            ),
        );
    }
    let observed = adapter
        .open_agent_complete(&handle, &request)
        .await
        .unwrap();
    assert_eq!(observed.authority_fence, request.authority_fence);
    assert_eq!(observed.receipt.rt_op_id, request.request.rt_op_id);
}
