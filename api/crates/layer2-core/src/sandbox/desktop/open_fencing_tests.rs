use super::*;
use crate::sandbox::store::{DesktopSessionRequest, SandboxSessionStore, SandboxStoreError};
use layer3_adapter::{
    desktop_ownership::{
        DesktopOpenError, DesktopOwnedRuntime, DesktopOwnership, DesktopOwnershipChallenge,
        DesktopOwnershipControl,
    },
    AdapterError, DesktopConnection as AdapterDesktopConnection, DesktopConnectionHandle,
    DesktopFrame, RuntimeHandle,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};

#[path = "open_fencing_tests/adapter.rs"]
mod adapter;
use adapter::UnsupportedReceiver;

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
    ChallengeFailed(AdapterError),
    DiscoveryStarting,
    OpenReleased(AdapterError),
    OpenUncertain(AdapterError),
    UnsupportedAfterInstall {
        receiver: Arc<UnsupportedReceiver>,
        expose_port: bool,
    },
    OpenThenInvalidateMigration {
        revoke_succeeds: bool,
    },
    OpenRecorded(Arc<RelayTracker>),
}

#[derive(Default)]
struct RelayTracker {
    frames: AtomicUsize,
    renewal_challenges: AtomicUsize,
}

struct MockControl {
    revoke_succeeds: bool,
    revokes: Arc<AtomicUsize>,
    relay: Option<Arc<RelayTracker>>,
}

#[async_trait::async_trait]
impl DesktopOwnershipControl for MockControl {
    async fn ownership_challenge(&self) -> layer3_adapter::Result<DesktopOwnershipChallenge> {
        if let Some(relay) = &self.relay {
            relay.renewal_challenges.fetch_add(1, Ordering::SeqCst);
        }
        Err(AdapterError::Unsupported(
            "desktop ownership challenge".into(),
        ))
    }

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
    relay: Option<Arc<RelayTracker>>,
}

#[async_trait::async_trait]
impl AdapterDesktopConnection for MockConnection {
    async fn recv(&mut self) -> layer3_adapter::Result<Option<DesktopFrame>> {
        Ok(None)
    }

    async fn send(&mut self, _: DesktopFrame) -> layer3_adapter::Result<()> {
        if let Some(relay) = &self.relay {
            relay.frames.fetch_add(1, Ordering::SeqCst);
        }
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
    async fn check_readiness(
        &self,
        _: &RuntimeHandle,
        sandbox_id: &str,
        expected_boot: Option<&str>,
        _: Option<&layer3_adapter::RuntimeStatusRequest>,
    ) -> layer3_adapter::Result<()> {
        assert_eq!(sandbox_id, self.sandbox_id.0.as_str());
        assert_eq!(expected_boot, None);
        if matches!(self.mode, OpenMode::DiscoveryStarting) {
            return Err(AdapterError::DesktopStarting);
        }
        Ok(())
    }

    async fn challenge(
        &self,
        _: &RuntimeHandle,
    ) -> layer3_adapter::Result<DesktopOwnershipChallenge> {
        if let OpenMode::ChallengeFailed(error) = &self.mode {
            return Err(error.clone());
        }
        assert!(!matches!(self.mode, OpenMode::DiscoveryStarting));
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
        let (revoke_succeeds, relay) = match &self.mode {
            OpenMode::ChallengeFailed(_) | OpenMode::DiscoveryStarting => {
                unreachable!("challenge already failed")
            }
            OpenMode::OpenReleased(error) => return Err(DesktopOpenError::released(error.clone())),
            OpenMode::OpenUncertain(error) => {
                return Err(DesktopOpenError::uncertain(error.clone()))
            }
            OpenMode::UnsupportedAfterInstall { .. } => unreachable!("uses the receiver mock"),
            OpenMode::OpenRecorded(relay) => (true, Some(relay.clone())),
            OpenMode::OpenThenInvalidateMigration { revoke_succeeds } => {
                crate::sandbox::runtime_migration_guard::invalidate_activity_for_test(
                    &self.sandbox_id,
                );
                (*revoke_succeeds, None)
            }
        };
        Ok(Box::new(MockConnection {
            control: Arc::new(MockControl {
                revoke_succeeds,
                revokes: self.revokes.clone(),
                relay: relay.clone(),
            }),
            relay,
        }))
    }
}

pub(super) fn fixture_adapter(sandbox_id: SandboxId) -> Arc<dyn layer3_adapter::SandboxAdapter> {
    Arc::new(MockDesktopAdapter {
        mode: OpenMode::ChallengeFailed(AdapterError::Unsupported("fixture challenge".into())),
        sandbox_id,
        revokes: Arc::default(),
    })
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
    a.work.settle(a.work.ready_at.clone());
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
async fn restricted_owner_can_discover_desktop_but_cannot_open_it() {
    use crate::sandbox::runtime_credit::{RuntimeCreditGate, RuntimeCreditRefusal};

    struct Restricted;
    #[async_trait::async_trait]
    impl RuntimeCreditGate for Restricted {
        async fn require_runtime_credit(
            &self,
            payer: &SubjectId,
        ) -> Result<(), RuntimeCreditRefusal> {
            assert_eq!(payer, &SubjectId::new("owner"));
            Err(RuntimeCreditRefusal::Restricted)
        }

        async fn require_cached_credit(&self, _: &SubjectId) -> Result<(), RuntimeCreditRefusal> {
            panic!("a fresh Desktop connection must use preflight")
        }
    }

    let (service, sessions, _, caller, id) = setup(
        "sbx_desktop_restricted",
        OpenMode::ChallengeFailed(AdapterError::DesktopFailed),
        false,
    )
    .await;
    let service = service.with_runtime_credit(Some(Arc::new(Restricted)));
    assert!(service.available(&caller, &id).await.is_ok());
    assert!(matches!(
        service
            .open_authorized(&caller, &id, Arc::new(CurrentAuthority))
            .await,
        Err(DesktopError::CreditRestricted)
    ));
    assert_eq!(sessions.acquires.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn restricted_credit_stops_desktop_forwarding_before_receiver_renewal() {
    use crate::sandbox::runtime_credit::{RuntimeCreditGate, RuntimeCreditRefusal};
    use std::{future::pending, sync::atomic::AtomicBool};

    #[derive(Default)]
    struct Standing {
        restricted: AtomicBool,
        cached_reads: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl RuntimeCreditGate for Standing {
        async fn require_runtime_credit(
            &self,
            payer: &SubjectId,
        ) -> Result<(), RuntimeCreditRefusal> {
            assert_eq!(payer, &SubjectId::new("owner"));
            Ok(())
        }

        async fn require_cached_credit(
            &self,
            payer: &SubjectId,
        ) -> Result<(), RuntimeCreditRefusal> {
            assert_eq!(payer, &SubjectId::new("owner"));
            self.cached_reads.fetch_add(1, Ordering::SeqCst);
            if self.restricted.load(Ordering::SeqCst) {
                return Err(RuntimeCreditRefusal::Restricted);
            }
            Ok(())
        }
    }

    let relay = Arc::new(RelayTracker::default());
    let (service, sessions, revokes, caller, id) = setup(
        "sbx_desktop_credit_renewal",
        OpenMode::OpenRecorded(relay.clone()),
        false,
    )
    .await;
    let standing = Arc::new(Standing::default());
    let service = service.with_runtime_credit(Some(standing.clone()));
    let mut connection = service
        .open_authorized(&caller, &id, Arc::new(CurrentAuthority))
        .await
        .unwrap();
    let claim = sessions.claim.lock().unwrap().clone().unwrap();
    assert_eq!(standing.cached_reads.load(Ordering::SeqCst), 1);
    connection
        .send(DesktopFrame::Binary(vec![1]))
        .await
        .unwrap();
    assert_eq!(relay.frames.load(Ordering::SeqCst), 1);

    standing.restricted.store(true, Ordering::SeqCst);
    let waiting = connection.while_authorized(pending::<()>());
    let result = tokio::time::timeout(std::time::Duration::from_secs(4), waiting)
        .await
        .expect("the first renewal closes the relay before the original claim expires");
    assert!(matches!(result, Err(DesktopError::Unavailable)));
    assert_eq!(standing.cached_reads.load(Ordering::SeqCst), 2);
    assert_eq!(relay.renewal_challenges.load(Ordering::SeqCst), 0);
    assert!(matches!(
        connection.send(DesktopFrame::Binary(vec![2])).await,
        Err(DesktopError::Unavailable)
    ));
    assert_eq!(relay.frames.load(Ordering::SeqCst), 1);
    assert!(sessions.claim.lock().unwrap().as_ref() == Some(&claim));
    assert_eq!(sessions.releases.load(Ordering::SeqCst), 0);
    assert_eq!(revokes.load(Ordering::SeqCst), 0);

    service.close_connection(&mut connection).await;
    assert_eq!(revokes.load(Ordering::SeqCst), 1);
    assert_eq!(sessions.releases.load(Ordering::SeqCst), 1);
    assert!(sessions.claim.lock().unwrap().is_none());
}

#[tokio::test]
async fn discovery_without_an_ownership_receiver_is_retryable() {
    let (service, sessions, _, caller, id) = setup(
        "sbx_desktop_no_receiver",
        OpenMode::UnsupportedAfterInstall {
            receiver: Arc::default(),
            expose_port: false,
        },
        false,
    )
    .await;
    assert!(matches!(
        service.available(&caller, &id).await,
        Err(DesktopError::RuntimeUnavailable)
    ));
    assert_eq!(sessions.acquires.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn discovery_and_the_upgrade_race_defer_before_claiming_the_desktop() {
    let (starting, sessions, _, caller, id) =
        setup("sbx_desktop_starting", OpenMode::DiscoveryStarting, false).await;
    assert!(matches!(
        starting.available(&caller, &id).await,
        Err(DesktopError::Starting)
    ));
    assert_eq!(sessions.acquires.load(Ordering::SeqCst), 0);

    let (restarting, sessions, _, caller, id) = setup(
        "sbx_desktop_restarting",
        OpenMode::ChallengeFailed(AdapterError::DesktopStarting),
        false,
    )
    .await;
    assert!(restarting.available(&caller, &id).await.is_ok());
    assert!(matches!(
        restarting
            .open_authorized(&caller, &id, Arc::new(CurrentAuthority))
            .await,
        Err(DesktopError::Starting)
    ));
    assert_eq!(sessions.acquires.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn failed_challenge_returns_runtime_failed_without_acquiring_claim() {
    let (service, sessions, _, caller, id) = setup(
        "sbx_challenge_failed",
        OpenMode::ChallengeFailed(AdapterError::DesktopFailed),
        false,
    )
    .await;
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
async fn unsupported_runtime_port_open_keeps_installed_claim() {
    assert_unsupported_after_install_holds_lease("sbx_unsupported_runtime_port", true).await;
}

#[tokio::test]
async fn unsupported_adapter_open_keeps_installed_claim() {
    assert_unsupported_after_install_holds_lease("sbx_unsupported_adapter", false).await;
}

async fn assert_unsupported_after_install_holds_lease(sandbox_name: &str, expose_port: bool) {
    let receiver = Arc::new(UnsupportedReceiver::default());
    let (service, sessions, _, caller, id) = setup(
        sandbox_name,
        OpenMode::UnsupportedAfterInstall {
            receiver: receiver.clone(),
            expose_port,
        },
        false,
    )
    .await;

    assert!(matches!(
        service
            .open_authorized(&caller, &id, Arc::new(CurrentAuthority))
            .await,
        Err(DesktopError::RuntimeUnavailable)
    ));
    {
        let installed = receiver.installed.lock().unwrap();
        let active_claim = sessions.claim.lock().unwrap();
        assert!(installed.is_some(), "the receiver installed the claim");
        assert!(installed.as_ref() == active_claim.as_ref());
    }
    assert!(matches!(
        service
            .open_authorized(&caller, &id, Arc::new(CurrentAuthority))
            .await,
        Err(DesktopError::Busy)
    ));
    assert_eq!(sessions.acquires.load(Ordering::SeqCst), 1);
    assert_eq!(sessions.releases.load(Ordering::SeqCst), 0);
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
