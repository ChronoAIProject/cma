use super::*;
use crate::agent_ownership::coordination::HeartbeatError;
use cma_sandbox_adapter::owner_protocol::{ReceiverRevocation, TransportAuthority};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex,
};

#[derive(Default)]
pub(super) struct Store {
    pub inner: test_support::MemoryOwnershipStore,
    pub release_calls: AtomicUsize,
    pub owner_calls: AtomicUsize,
    pub release_mode: AtomicUsize,
    pub renewal: Mutex<Option<Result<Option<OwnershipLease>, OwnershipError>>>,
    pub observation: Mutex<Option<Option<OwnershipLease>>>,
    /// Holds an acquisition or renewal until `resume`: 1 before its commit, 2 after it.
    pub stall: AtomicUsize,
    pub entered: tokio::sync::Notify,
    pub resume: tokio::sync::Notify,
    /// Answers about the expiry of a member, in order. Without one the store is unavailable.
    pub expiry: Mutex<std::collections::VecDeque<Result<bool, OwnershipError>>>,
}

impl Store {
    async fn stall(&self, stage: usize, chosen: usize) {
        if stage == chosen {
            self.entered.notify_one();
            self.resume.notified().await;
        }
    }
}

#[async_trait::async_trait]
impl OwnershipStore for Store {
    async fn register(&self, member: Member) -> Result<Membership, OwnershipError> {
        self.inner.register(member).await
    }
    async fn heartbeat(&self, id: &str, draining: bool) -> Result<Membership, OwnershipError> {
        self.inner.heartbeat(id, draining).await
    }
    async fn heartbeat_until(
        &self,
        id: &str,
        until: tokio::time::Instant,
    ) -> Result<Membership, HeartbeatError> {
        self.inner.heartbeat_until(id, until).await
    }

    async fn membership(&self) -> Result<Membership, OwnershipError> {
        self.inner.membership().await
    }
    async fn member_expiry_confirmed(&self, _: &str) -> Result<bool, OwnershipError> {
        let answer = self.expiry.lock().unwrap().pop_front();
        answer.unwrap_or_else(|| Err(OwnershipError::Unavailable("no expiry answer".into())))
    }
    async fn owner(&self, id: &AgentId) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.owner_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(observation) = self.observation.lock().unwrap().clone() {
            return Ok(observation);
        }
        self.inner.owner(id).await
    }
    async fn has_owner_history(&self, id: &AgentId) -> Result<bool, OwnershipError> {
        self.inner.has_owner_history(id).await
    }
    async fn acquire(
        &self,
        id: &AgentId,
        instance: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        let chosen = self.stall.load(Ordering::SeqCst);
        self.stall(1, chosen).await;
        let granted = self.inner.acquire(id, instance).await;
        self.stall(2, chosen).await;
        granted
    }
    async fn renew(&self, token: &OwnershipToken) -> Result<OwnershipLease, OwnershipError> {
        let chosen = self.stall.load(Ordering::SeqCst);
        self.stall(1, chosen).await;
        let renewed = self.inner.renew(token).await;
        self.stall(2, chosen).await;
        renewed
    }
    async fn renew_for_custody(
        &self,
        token: &OwnershipToken,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        if let Some(result) = self.renewal.lock().unwrap().take() {
            return result;
        }
        self.renew(token).await.map(Some)
    }
    async fn release(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.release_calls.fetch_add(1, Ordering::SeqCst);
        let mode = self.release_mode.load(Ordering::SeqCst);
        if mode != 1 {
            self.inner.release(token).await?;
        }
        if mode != 0 {
            return Err(OwnershipError::Unavailable(
                "synthetic release reply lost".into(),
            ));
        }
        Ok(())
    }
    async fn check(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.inner.check(token).await
    }
}

pub(super) struct Receiver {
    identity: String,
    pub fail: AtomicBool,
    pub calls: AtomicUsize,
}

impl Receiver {
    pub fn install(authority: &Authority, identity: &str, fail: bool) -> Arc<Self> {
        let receiver = Arc::new(Self {
            identity: identity.into(),
            fail: AtomicBool::new(fail),
            calls: AtomicUsize::new(0),
        });
        authority.register_receiver(receiver.clone()).unwrap();
        authority.begin_receiver_confirmation(identity).unwrap();
        authority.receiver_confirmed(identity);
        receiver
    }
}

#[async_trait::async_trait]
impl ReceiverRevocation for Receiver {
    fn identity(&self) -> String {
        self.identity.clone()
    }
    async fn revoke(&self) -> cma_sandbox_adapter::Result<()> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            Err(cma_sandbox_adapter::AdapterError::Unavailable(
                "synthetic receiver unavailable".into(),
            ))
        } else {
            Ok(())
        }
    }
    async fn settle_typed(
        &self,
        _: &cma_sandbox_adapter::owner_protocol::ReceiverSettlementWatch,
    ) -> Result<
        cma_sandbox_adapter::owner_protocol::ReceiverCleanup,
        cma_sandbox_adapter::owner_protocol::ReceiverSettlementFailure,
    > {
        self.revoke()
            .await
            .map(|()| cma_sandbox_adapter::owner_protocol::ReceiverCleanup::Acknowledged)
            .map_err(|_| cma_sandbox_adapter::owner_protocol::ReceiverSettlementFailure::Unavailable)
    }
}

pub(super) async fn manager(
    store: Arc<dyn OwnershipStore>,
    pacing: bool,
    capacity: u32,
) -> Arc<OwnershipCoordinator> {
    OwnershipCoordinator::register_with_policy(
        store,
        Member {
            instance_id: "manager".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://manager.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: capacity,
        },
        pacing,
        MaintenancePolicy::ContainFailures,
    )
    .await
    .unwrap()
}
