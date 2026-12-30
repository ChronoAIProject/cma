//! Membership stays dormant until the process can serve the work it would own.
//!
//! A prepared coordinator holds its member record without registering it. No
//! peer can place an Agent on it, invite it to claim one or observe it in the
//! membership while startup is still proving it can serve. Activation registers
//! the record once; termination before activation leaves nothing registered.
use super::*;

impl OwnershipCoordinator {
    /// Prepare membership without store IO. Until `activate` succeeds the
    /// coordinator is not ready and acquires nothing.
    pub fn prepare(store: Arc<dyn OwnershipStore>, member: Member) -> Arc<Self> {
        Self::prepare_with_cleanup_pacing(store, member, false)
    }

    pub fn prepare_with_cleanup_pacing(
        store: Arc<dyn OwnershipStore>,
        member: Member,
        enabled: bool,
    ) -> Arc<Self> {
        Self::prepare_with_policy(store, member, enabled, MaintenancePolicy::Legacy)
    }

    pub fn prepare_with_policy(
        store: Arc<dyn OwnershipStore>,
        member: Member,
        cleanup_pacing: bool,
        policy: MaintenancePolicy,
    ) -> Arc<Self> {
        Self::prepare_with_policy_options(store, member, cleanup_pacing, policy, false)
    }

    /// Prepare membership with both the failure policy and optional batch renewal.
    pub fn prepare_with_policy_options(
        store: Arc<dyn OwnershipStore>,
        member: Member,
        cleanup_pacing: bool,
        policy: MaintenancePolicy,
        batch_renewal: bool,
    ) -> Arc<Self> {
        let capacity = member.max_owned_agents as usize;
        Arc::new(Self {
            instance_id: member.instance_id.clone(),
            batch_maintenance: batch_renewal && store.supports_batch_renewal(),
            maintenance: Mutex::new(()),
            lifecycle_claims: Default::default(),
            store,
            policy,
            capacity,
            cleanup_slots: tokio::sync::Semaphore::new(4),
            owned: std::sync::Mutex::new(BTreeMap::new()),
            #[cfg(feature = "qualification-hooks")]
            qualification_renewal: std::sync::OnceLock::new(),
            acquisition: RwLock::new(()),
            agent_acquisitions: acquisition_locks::AgentAcquisitionLocks::default(),
            acquired_wake: std::sync::OnceLock::new(),
            pause_lookup: std::sync::OnceLock::new(),
            cancelled_cursor: AtomicUsize::new(0),
            handoff_cursor: AtomicUsize::new(0),
            // Already passed: nothing is ready until registration sets it.
            member_deadline: Arc::new(std::sync::Mutex::new(Instant::now())),
            membership_updates: watch::channel(MembershipUpdate::Unavailable {
                sequence: 0,
                routing_generation: 0,
            })
            .0,
            membership_refresh: tokio::sync::Notify::new(),
            membership_sample_started: std::sync::Mutex::new(Instant::now()),
            skipped_heartbeats: AtomicU32::new(0),
            dependency_hold: AtomicBool::new(false),
            draining: AtomicBool::new(false),
            lifecycle: watch::channel(Lifecycle::Serving).0,
            retry: Mutex::new(super::super::heartbeat_retry::RetryState::default()),
            failed: watch::channel(false).0,
            cleanup_pacing: super::super::cleanup_pacing::CleanupPacing::new(
                cleanup_pacing,
                capacity,
            ),
            registration: std::sync::Mutex::new(Some(member)),
            registered: AtomicBool::new(false),
        })
    }

    pub fn is_registered(&self) -> bool {
        self.registered.load(Ordering::Acquire)
    }

    /// Register the prepared member. Serialized with acquisition and drain, so
    /// admission closed before registration registers nothing. A registration
    /// whose outcome is unknown fails the process; any committed row expires.
    pub async fn activate(&self) -> Result<(), OwnershipError> {
        let _acquisition = self.acquisition.write().await;
        if self.is_draining() || *self.failed.borrow() {
            return Err(OwnershipError::Stale);
        }
        if self.is_registered() {
            return self.is_ready().then_some(()).ok_or(OwnershipError::Stale);
        }
        let member = self
            .registration
            .lock()
            .unwrap()
            .take()
            .ok_or(OwnershipError::Stale)?;
        let started = Instant::now();
        let registered = async {
            let membership = bounded(self.store.register(member)).await?;
            let deadline = self.validate_heartbeat(started, &membership)?;
            let mut current = self.member_deadline.lock().unwrap();
            if self.is_draining() || *self.failed.borrow() {
                return Err(OwnershipError::Stale);
            }
            self.publish_membership(started, &membership, deadline)?;
            *current = deadline;
            self.registered.store(true, Ordering::Release);
            Ok(())
        }
        .await;
        match registered {
            Ok(()) => Ok(()),
            Err(error) => {
                self.failed.send_replace(true);
                Err(error)
            }
        }
    }
}

#[cfg(test)]
#[path = "coordinator_activation_tests.rs"]
mod tests;

#[cfg(test)]
pub(super) mod membership_test_support {
    use super::super::super::Membership;
    use super::*;
    use crate::agent_ownership::HeartbeatError;

    pub(in crate::agent_ownership) struct SampleStore {
        initial: Membership,
        pub heartbeat_read_started: std::sync::Mutex<Option<Instant>>,
        pub next_view: std::sync::Mutex<Option<(std::time::Duration, Membership)>>,
        replies: std::sync::Mutex<
            std::collections::VecDeque<tokio::sync::oneshot::Receiver<Membership>>,
        >,
        pub started: tokio::sync::Semaphore,
    }

    impl SampleStore {
        pub fn new(initial: Membership) -> Arc<Self> {
            Arc::new(Self {
                initial,
                heartbeat_read_started: std::sync::Mutex::default(),
                next_view: std::sync::Mutex::default(),
                replies: std::sync::Mutex::default(),
                started: tokio::sync::Semaphore::new(0),
            })
        }

        pub fn enqueue(&self) -> tokio::sync::oneshot::Sender<Membership> {
            let (send, receive) = tokio::sync::oneshot::channel();
            self.replies.lock().unwrap().push_back(receive);
            send
        }
    }

    #[async_trait::async_trait]
    impl OwnershipStore for SampleStore {
        async fn register(&self, _: Member) -> Result<Membership, OwnershipError> {
            self.membership().await
        }

        async fn heartbeat(&self, _: &str, _: bool) -> Result<Membership, OwnershipError> {
            let reply = self
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .expect("scripted heartbeat");
            self.started.add_permits(1);
            Ok(reply.await.expect("heartbeat response"))
        }

        async fn heartbeat_until(
            &self,
            id: &str,
            until: tokio::time::Instant,
        ) -> Result<Membership, HeartbeatError> {
            if tokio::time::Instant::now() >= until {
                return Err(HeartbeatError::Deadline);
            }
            tokio::time::timeout_at(until, self.heartbeat(id, false))
                .await
                .map_err(|_| HeartbeatError::Deadline)?
                .map_err(HeartbeatError::from)
        }

        async fn heartbeat_sample_until(
            &self,
            id: &str,
            until: Instant,
        ) -> Result<(Instant, Membership), HeartbeatError> {
            let started = Instant::now();
            let membership = self.heartbeat_until(id, until).await?;
            let sampled = self.heartbeat_read_started.lock().unwrap().take();
            Ok((sampled.unwrap_or(started), membership))
        }

        async fn membership(&self) -> Result<Membership, OwnershipError> {
            let next = self.next_view.lock().unwrap().take();
            if let Some((delay, view)) = next {
                tokio::time::sleep(delay).await;
                return Ok(view);
            }
            Ok(self.initial.clone())
        }

        async fn owner(&self, _: &AgentId) -> Result<Option<OwnershipLease>, OwnershipError> {
            unreachable!("membership-only fixture")
        }

        async fn has_owner_history(&self, _: &AgentId) -> Result<bool, OwnershipError> {
            unreachable!("membership-only fixture")
        }

        async fn acquire(
            &self,
            _: &AgentId,
            _: &str,
        ) -> Result<Option<OwnershipLease>, OwnershipError> {
            unreachable!("membership-only fixture")
        }

        async fn renew(&self, _: &OwnershipToken) -> Result<OwnershipLease, OwnershipError> {
            unreachable!("membership-only fixture")
        }

        async fn release(&self, _: &OwnershipToken) -> Result<(), OwnershipError> {
            unreachable!("membership-only fixture")
        }

        async fn check(&self, _: &OwnershipToken) -> Result<(), OwnershipError> {
            unreachable!("membership-only fixture")
        }
    }
}
