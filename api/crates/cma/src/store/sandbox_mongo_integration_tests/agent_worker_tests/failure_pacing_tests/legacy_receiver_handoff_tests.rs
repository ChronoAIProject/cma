use super::*;
use l3::owner_protocol::{ReceiverRevocation, TransportAuthority};
use layer2_core::agent_ownership::{test_support::MemoryOwnershipStore, Authority};
use std::sync::atomic::AtomicUsize;

struct Handoff {
    runtime: Runtime,
    store: Arc<MemoryOwnershipStore>,
    old_store: Arc<MemoryOwnershipStore>,
    old: Arc<OwnershipCoordinator>,
    peer: Arc<OwnershipCoordinator>,
    authority: Arc<Authority>,
    agent: AgentId,
}

impl Handoff {
    async fn new(failure: &'static str) -> Self {
        let runtime = Runtime::start(failure).await;
        let store = Arc::new(MemoryOwnershipStore::at_fixed_time(1));
        let old_store = store.client();
        let old = OwnershipCoordinator::register(old_store.clone(), member("old"))
            .await
            .unwrap();
        let agent = AgentId("handoff-agent".into());
        let authority = old.acquire(&agent).await.unwrap().unwrap();
        let peer = OwnershipCoordinator::register(store.client(), member("peer"))
            .await
            .unwrap();
        assert!(peer.acquire(&agent).await.unwrap().is_none());
        Self {
            runtime,
            store,
            old_store,
            old,
            peer,
            authority,
            agent,
        }
    }

    async fn attempt_owned_control(&self) {
        let handle = l3::RuntimeHandle::new(HANDLE);
        self.runtime
            .transport
            .bind_native_runtime(&handle, "fixture-sandbox", &"a".repeat(64))
            .await
            .unwrap();
        // Browser status is scoped to the Agent and negotiates its receiver.
        let request = l3::wire::RequestFrame::Browser(l3::BrowserRequest {
            sandbox_id: "fixture-sandbox".into(),
            runtime_generation: 1,
            boot_id: "a".repeat(32),
            agent_id: l3::AgentSlot::new(self.agent.as_str()),
            operation: l3::BrowserOperation::Status,
            observer: None,
            context_id: None,
        });
        self.authority
            .run(self.runtime.transport.exchange(&handle, request))
            .await
            .expect_err("a rejected receiver handshake must cancel the scoped owner");
        assert!(self.authority.receiver_cancelled());
        self.old.begin_drain().await;
    }

    async fn settle(&self) -> Result<(), layer2_core::agent_ownership::OwnershipError> {
        self.old
            .handoff(
                &self.authority,
                self.authority.revoke_transports_after_local_drain(),
            )
            .await
    }

    fn allow_revocation_acknowledgement(&self) {
        self.runtime.counts.cleanup.store(true, Ordering::SeqCst);
    }

    async fn assert_original_lease(&self) {
        assert_eq!(self.store.membership().await.unwrap().now_ms, 1);
        assert_eq!(
            self.store.owner(&self.agent).await.unwrap().unwrap().token,
            self.authority.token,
        );
        assert!(self.peer.acquire(&self.agent).await.unwrap().is_none());
    }

    async fn assert_peer_took_over(&self, revocations: usize, confirmations: usize) {
        assert_eq!(self.store.membership().await.unwrap().now_ms, 1);
        let peer = self.peer.acquire(&self.agent).await.unwrap().unwrap();
        assert_eq!(peer.token.epoch, self.authority.token.epoch + 1);
        assert_eq!(self.runtime.revocations(), revocations);
        self.runtime
            .assert_counts_with_confirmation(1, confirmations);
    }
}

#[tokio::test]
async fn receiver_handoff_releases_before_expiry_after_acknowledged_revocation() {
    let fixture = Handoff::new("capability_missing").await;
    fixture.attempt_owned_control().await;
    fixture.assert_original_lease().await;
    fixture.allow_revocation_acknowledgement();
    fixture.settle().await.unwrap();
    fixture.assert_peer_took_over(1, 0).await;
}

#[tokio::test]
async fn receiver_handoff_retains_lease_after_refused_revocation() {
    for (failure, confirmations) in [
        ("capability_missing", 0),
        ("challenge_protocol_mismatch", 0),
        ("challenge_lifetime_mismatch", 0),
        ("malformed", 0),
        ("auth", 0),
        ("confirm_ambiguous", 1),
    ] {
        let fixture = Handoff::new(failure).await;
        fixture.attempt_owned_control().await;
        assert!(fixture.settle().await.is_err(), "{failure}");
        fixture.assert_original_lease().await;
        assert_eq!(fixture.runtime.revocations(), 1);
        fixture
            .runtime
            .assert_counts_with_confirmation(1, confirmations);
        fixture.allow_revocation_acknowledgement();
        fixture.settle().await.unwrap();
        fixture.assert_peer_took_over(2, confirmations).await;
    }
}

#[tokio::test]
async fn receiver_handoff_retries_exact_token_release_after_acknowledged_revocation() {
    let fixture = Handoff::new("confirm_ambiguous").await;
    fixture.attempt_owned_control().await;
    fixture.allow_revocation_acknowledgement();
    fixture.old_store.partition(true);
    assert!(fixture.settle().await.is_err());
    fixture.old_store.partition(false);
    fixture.assert_original_lease().await;
    assert_eq!(fixture.runtime.revocations(), 1);
    fixture
        .runtime
        .counts
        .cleanup
        .store(false, Ordering::SeqCst);
    fixture.settle().await.unwrap();
    fixture.assert_peer_took_over(1, 1).await;
}

#[derive(Default)]
struct OneShotAcknowledgement {
    calls: AtomicUsize,
}

#[async_trait::async_trait]
impl ReceiverRevocation for OneShotAcknowledgement {
    fn identity(&self) -> String {
        "supported-sibling".into()
    }

    async fn revoke(&self) -> l3::Result<()> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            Ok(())
        } else {
            Err(l3::AdapterError::Unavailable(
                "fixture runtime retired after its acknowledgement".into(),
            ))
        }
    }
}

#[tokio::test]
async fn receiver_handoff_retries_refused_revocation_without_reopening_acknowledged_sibling() {
    let fixture = Handoff::new("capability_missing").await;
    let acknowledged = Arc::new(OneShotAcknowledgement::default());
    fixture
        .authority
        .register_receiver(acknowledged.clone())
        .unwrap();
    fixture.attempt_owned_control().await;
    assert!(fixture.settle().await.is_err());
    fixture.assert_original_lease().await;
    assert_eq!(acknowledged.calls.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.runtime.revocations(), 1);

    fixture.allow_revocation_acknowledgement();
    fixture.settle().await.unwrap();
    assert_eq!(acknowledged.calls.load(Ordering::SeqCst), 1);
    fixture.assert_peer_took_over(2, 0).await;
}

struct UnresolvedSibling;

#[async_trait::async_trait]
impl ReceiverRevocation for UnresolvedSibling {
    fn identity(&self) -> String {
        "zzz-sibling".into()
    }

    async fn revoke(&self) -> l3::Result<()> {
        Err(l3::AdapterError::Unavailable(
            "fixture acknowledgement lost".into(),
        ))
    }
}

#[tokio::test]
async fn receiver_handoff_cannot_settle_an_unresolved_sibling() {
    let fixture = Handoff::new("capability_missing").await;
    fixture
        .authority
        .register_receiver(Arc::new(UnresolvedSibling))
        .unwrap();
    fixture.attempt_owned_control().await;
    fixture.allow_revocation_acknowledgement();
    assert!(fixture.settle().await.is_err());
    fixture.assert_original_lease().await;
    assert_eq!(fixture.runtime.revocations(), 1);
    assert!(fixture.settle().await.is_err());
    fixture.assert_original_lease().await;
    assert_eq!(fixture.runtime.revocations(), 1);
    fixture.runtime.assert_counts(1);
}
