use super::*;
use crate::sandbox::store::{DesktopSessionRequest, SandboxSessionStore, SandboxStoreError};
use layer3_adapter::{
    desktop_ownership::{
        DesktopOpenError, DesktopOwnedRuntime, DesktopOwnership, DesktopOwnershipChallenge,
        DesktopOwnershipControl,
    },
    AdapterCapabilities, AdapterError, AgentCloseRequest, AgentHomeRemoveRequest, AgentHomeRequest,
    AgentOpenRequest, AgentSlot, CheckpointReceipt, CheckpointRequest, ConversationChannel,
    ConversationSnapshot, ConversationUpdate, CredentialFrame,
    DesktopConnection as AdapterDesktopConnection, DesktopConnectionHandle, DesktopFrame,
    InstallReceipt, InstallRequest, ResourceReading, RestoreRequest, Result as AdapterResult,
    RuntimeHandle, SandboxAdapter, SandboxSpec, SetupReceipt, WorkspaceReceipt,
    WorkspaceRemoveRequest, WorkspaceRequest, WorkspaceSetupRequest, WorktreeReceipt, WorktreeRef,
    WorktreeRequest,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};
use tokio::sync::mpsc;

struct CurrentAuthority;

#[async_trait::async_trait]
impl DesktopAuthorization for CurrentAuthority {
    async fn current(&self, _: &Caller) -> Result<(), DesktopError> {
        Ok(())
    }
}

#[derive(Default)]
struct SessionTracker {
    claim: Mutex<Option<DesktopOwnership>>,
    acquires: AtomicUsize,
    releases: AtomicUsize,
    epoch: AtomicUsize,
}

#[async_trait::async_trait]
impl SandboxSessionStore for SessionTracker {
    async fn acquire_exclusive_sandbox_session(
        &self,
        request: &DesktopSessionRequest,
    ) -> Result<DesktopOwnership, SandboxStoreError> {
        let mut claim = self.claim.lock().unwrap();
        if claim.is_some() {
            return Err(SandboxStoreError::Conflict);
        }
        let epoch = self.epoch.fetch_add(1, Ordering::SeqCst) as u64 + 1;
        let owner = DesktopOwnership {
            sandbox_id: request.sandbox_id.to_string(),
            session_id: request.session_id.clone(),
            runtime_id: request.runtime.runtime_id.clone(),
            boot_id: request.runtime.boot_id.clone(),
            epoch,
            issued_at_ms: 1,
            expires_at_ms: 15_001,
        };
        *claim = Some(owner.clone());
        self.acquires.fetch_add(1, Ordering::SeqCst);
        Ok(owner)
    }

    async fn release_exclusive_sandbox_session(
        &self,
        owner: &DesktopOwnership,
    ) -> Result<(), SandboxStoreError> {
        let mut claim = self.claim.lock().unwrap();
        if claim.as_ref() == Some(owner) {
            *claim = None;
            self.releases.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    async fn has_open_sandbox_session(
        &self,
        _sandbox_id: &SandboxId,
        _observed_at: &str,
    ) -> Result<bool, SandboxStoreError> {
        Ok(self.claim.lock().unwrap().is_some())
    }

    async fn open_sandbox_session(
        &self,
        _: &SandboxId,
        _: &str,
        _: &str,
    ) -> Result<(), SandboxStoreError> {
        unreachable!()
    }

    async fn renew_sandbox_session(
        &self,
        _: &SandboxId,
        _: &str,
        _: &str,
    ) -> Result<(), SandboxStoreError> {
        unreachable!()
    }

    async fn close_sandbox_session(&self, _: &SandboxId, _: &str) -> Result<(), SandboxStoreError> {
        unreachable!()
    }
}

#[derive(Clone)]
enum OpenMode {
    ChallengeFailed,
    OpenReleased(AdapterError),
    OpenUncertain(AdapterError),
    OpenThenInvalidateMigration { revoke_succeeds: bool },
}

struct MockControl {
    revoke_succeeds: bool,
    revokes: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl DesktopOwnershipControl for MockControl {
    async fn revoke_ownership(&self, _: &DesktopOwnership) -> layer3_adapter::Result<()> {
        self.revokes.fetch_add(1, Ordering::SeqCst);
        if self.revoke_succeeds {
            Ok(())
        } else {
            Err(AdapterError::Unavailable("revoke unacknowledged".into()))
        }
    }
}

struct MockConnection {
    control: Arc<dyn DesktopOwnershipControl>,
}

#[async_trait::async_trait]
impl AdapterDesktopConnection for MockConnection {
    async fn recv(&mut self) -> layer3_adapter::Result<Option<DesktopFrame>> {
        Ok(None)
    }

    async fn send(&mut self, _: DesktopFrame) -> layer3_adapter::Result<()> {
        Ok(())
    }

    fn ownership_control(&self) -> Option<Arc<dyn DesktopOwnershipControl>> {
        Some(self.control.clone())
    }
}

struct MockDesktopAdapter {
    mode: OpenMode,
    sandbox_id: SandboxId,
    revokes: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl DesktopOwnedRuntime for MockDesktopAdapter {
    async fn challenge(
        &self,
        _: &RuntimeHandle,
    ) -> layer3_adapter::Result<DesktopOwnershipChallenge> {
        if matches!(self.mode, OpenMode::ChallengeFailed) {
            return Err(AdapterError::DesktopFailed);
        }
        Ok(DesktopOwnershipChallenge {
            nonce: "nonce-1".into(),
            valid_for_ms: 10_000,
        })
    }

    async fn open(
        &self,
        _: &RuntimeHandle,
        _: &DesktopOwnership,
        _: &DesktopOwnershipChallenge,
    ) -> layer3_adapter::Result<DesktopConnectionHandle> {
        panic!("open_owned must route through open_fenced")
    }

    async fn open_fenced(
        &self,
        _: &RuntimeHandle,
        _: &DesktopOwnership,
        _: &DesktopOwnershipChallenge,
    ) -> Result<DesktopConnectionHandle, DesktopOpenError> {
        match &self.mode {
            OpenMode::ChallengeFailed => unreachable!("challenge already failed"),
            OpenMode::OpenReleased(error) => Err(DesktopOpenError::released(error.clone())),
            OpenMode::OpenUncertain(error) => Err(DesktopOpenError::uncertain(error.clone())),
            OpenMode::OpenThenInvalidateMigration { revoke_succeeds } => {
                crate::sandbox::runtime_migration_guard::invalidate_activity_for_test(
                    &self.sandbox_id,
                );
                Ok(Box::new(MockConnection {
                    control: Arc::new(MockControl {
                        revoke_succeeds: *revoke_succeeds,
                        revokes: self.revokes.clone(),
                    }),
                }))
            }
        }
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for MockDesktopAdapter {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    fn desktop_ownership(&self, _: &RuntimeHandle) -> Option<&dyn DesktopOwnedRuntime> {
        Some(self)
    }

    async fn provision(&self, _: &SandboxSpec) -> AdapterResult<RuntimeHandle> {
        unreachable!()
    }
    async fn run_install(
        &self,
        _: &RuntimeHandle,
        _: &InstallRequest,
    ) -> AdapterResult<InstallReceipt> {
        unreachable!()
    }
    async fn deliver_credential(&self, _: &RuntimeHandle, _: CredentialFrame) -> AdapterResult<()> {
        unreachable!()
    }
    async fn prepare_workspace(
        &self,
        _: &RuntimeHandle,
        _: &WorkspaceRequest,
    ) -> AdapterResult<WorkspaceReceipt> {
        unreachable!()
    }
    async fn run_workspace_setup(
        &self,
        _: &RuntimeHandle,
        _: &WorkspaceSetupRequest,
    ) -> AdapterResult<SetupReceipt> {
        unreachable!()
    }
    async fn remove_workspace(
        &self,
        _: &RuntimeHandle,
        _: &WorkspaceRemoveRequest,
    ) -> AdapterResult<()> {
        unreachable!()
    }
    async fn add_worktree(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &WorktreeRequest,
    ) -> AdapterResult<WorktreeReceipt> {
        unreachable!()
    }
    async fn remove_worktree(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &WorktreeRef,
    ) -> AdapterResult<()> {
        unreachable!()
    }
    async fn materialize_agent_home(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentHomeRequest,
    ) -> AdapterResult<()> {
        unreachable!()
    }
    async fn remove_agent_home(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentHomeRemoveRequest,
    ) -> AdapterResult<()> {
        unreachable!()
    }
    async fn open_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: mpsc::Sender<ConversationUpdate>,
    ) -> AdapterResult<ConversationChannel> {
        unreachable!()
    }
    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: &str,
        _: mpsc::Sender<ConversationUpdate>,
    ) -> AdapterResult<ConversationChannel> {
        unreachable!()
    }
    async fn close_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentCloseRequest,
    ) -> AdapterResult<()> {
        unreachable!()
    }
    async fn capture_agent(
        &self,
        _: &RuntimeHandle,
        _: &AgentSlot,
    ) -> AdapterResult<ConversationSnapshot> {
        unreachable!()
    }
    async fn checkpoint(
        &self,
        _: &RuntimeHandle,
        _: &CheckpointRequest,
    ) -> AdapterResult<CheckpointReceipt> {
        unreachable!()
    }
    async fn restore(&self, _: &RuntimeHandle, _: &RestoreRequest) -> AdapterResult<()> {
        unreachable!()
    }
    async fn resources(&self, _: &RuntimeHandle) -> AdapterResult<ResourceReading> {
        unreachable!()
    }
    async fn teardown(&self, _: &RuntimeHandle) -> AdapterResult<()> {
        unreachable!()
    }
}

async fn setup(
    sandbox_name: &str,
    mode: OpenMode,
    migration_tracking: bool,
) -> (
    DesktopService,
    Arc<SessionTracker>,
    Arc<AtomicUsize>,
    Caller,
    AgentId,
) {
    let store = Arc::new(store::InMemorySandboxStore::default());
    let mut root = desktop_sandbox(true, SandboxStatus::Active, true);
    let sandbox_id = SandboxId(sandbox_name.into());
    root.id = sandbox_id.clone();
    store.create_sandbox(root).await.unwrap();
    let mut ws = workspace();
    ws.sandbox_id = sandbox_id.clone();
    store.create_workspace(ws).await.unwrap();
    let mut wt = worktree();
    wt.sandbox_id = sandbox_id.clone();
    store.create_worktree(wt).await.unwrap();
    let mut a = agent();
    a.sandbox_id = sandbox_id.clone();
    a.status = AgentStatus::Ready;
    a.conversation.conversation_id = Some("conversation".into());
    a.conversation.runtime_generation = Some(1);
    a.work.step = AgentWorkStep::None;
    store.create_agent(a).await.unwrap();

    let sessions = Arc::new(SessionTracker::default());
    let revokes = Arc::new(AtomicUsize::new(0));
    let adapter = Arc::new(MockDesktopAdapter {
        mode,
        sandbox_id,
        revokes: revokes.clone(),
    });
    let service = DesktopService::new(
        AgentReadService::new(store, Arc::new(Resources)).with_sessions(sessions.clone()),
        adapter,
    )
    .with_admission(DesktopAdmission::Protected)
    .with_runtime_migration_tracking(migration_tracking);
    let caller = Caller::new(
        SubjectId("owner".into()),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    (
        service,
        sessions,
        revokes,
        caller,
        AgentId("agt_test".into()),
    )
}

#[tokio::test]
async fn failed_challenge_returns_runtime_failed_without_acquiring_claim() {
    let (service, sessions, _, caller, id) =
        setup("sbx_challenge_failed", OpenMode::ChallengeFailed, false).await;
    assert!(matches!(
        service
            .open_authorized(&caller, &id, Arc::new(CurrentAuthority))
            .await,
        Err(DesktopError::RuntimeFailed)
    ));
    assert_eq!(sessions.acquires.load(Ordering::SeqCst), 0);
    assert_eq!(sessions.releases.load(Ordering::SeqCst), 0);
    assert!(service.available(&caller, &id).await.is_ok());
}

#[tokio::test]
async fn released_open_failure_frees_claim_and_preserves_error_while_uncertain_retains_claim() {
    let (service, sessions, _, caller, id) = setup(
        "sbx_open_released_failed",
        OpenMode::OpenReleased(AdapterError::DesktopFailed),
        false,
    )
    .await;
    assert!(matches!(
        service
            .open_authorized(&caller, &id, Arc::new(CurrentAuthority))
            .await,
        Err(DesktopError::RuntimeFailed)
    ));
    assert_eq!(sessions.acquires.load(Ordering::SeqCst), 1);
    assert_eq!(sessions.releases.load(Ordering::SeqCst), 1);
    assert!(service.available(&caller, &id).await.is_ok());

    let (service, sessions, _, caller, id) = setup(
        "sbx_open_released_retryable",
        OpenMode::OpenReleased(AdapterError::Unavailable("handshake refused".into())),
        false,
    )
    .await;
    assert!(matches!(
        service
            .open_authorized(&caller, &id, Arc::new(CurrentAuthority))
            .await,
        Err(DesktopError::RuntimeUnavailable)
    ));
    assert_eq!(sessions.acquires.load(Ordering::SeqCst), 1);
    assert_eq!(sessions.releases.load(Ordering::SeqCst), 1);
    assert!(service.available(&caller, &id).await.is_ok());

    let (service, sessions, _, caller, id) = setup(
        "sbx_open_uncertain",
        OpenMode::OpenUncertain(AdapterError::DesktopFailed),
        false,
    )
    .await;
    assert!(matches!(
        service
            .open_authorized(&caller, &id, Arc::new(CurrentAuthority))
            .await,
        Err(DesktopError::RuntimeFailed)
    ));
    assert_eq!(sessions.acquires.load(Ordering::SeqCst), 1);
    assert_eq!(sessions.releases.load(Ordering::SeqCst), 0);
    assert!(matches!(
        service.available(&caller, &id).await,
        Err(DesktopError::Busy)
    ));
}

#[tokio::test]
async fn migration_guard_opened_failure_revokes_and_releases_only_when_confirmed() {
    for (name, revoke_succeeds) in [
        ("sbx_migration_revoked", true),
        ("sbx_migration_uncertain", false),
    ] {
        let (service, sessions, revokes, caller, id) = setup(
            name,
            OpenMode::OpenThenInvalidateMigration { revoke_succeeds },
            true,
        )
        .await;
        assert!(matches!(
            service
                .open_authorized(&caller, &id, Arc::new(CurrentAuthority))
                .await,
            Err(DesktopError::AuthorityUnavailable)
        ));
        assert_eq!(revokes.load(Ordering::SeqCst), 1);
        assert_eq!(sessions.acquires.load(Ordering::SeqCst), 1);
        assert_eq!(
            sessions.releases.load(Ordering::SeqCst),
            usize::from(revoke_succeeds)
        );
        if revoke_succeeds {
            assert!(service.available(&caller, &id).await.is_ok());
        } else {
            assert!(matches!(
                service.available(&caller, &id).await,
                Err(DesktopError::Busy)
            ));
        }
    }
}
