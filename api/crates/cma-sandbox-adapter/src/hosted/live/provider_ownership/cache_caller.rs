use super::*;
use crate::hosted_provider_receiver_selection_policy::held_receiver_cache_admitted;
use crate::hosted_provider_ownership_retry_policy::{
    idle_lease_evictable, receiver_attempt_nanos, revoked_lease_evictable,
};

#[path = "status.rs"]
mod status;
pub(super) use status::confirmation_started;

static NEXT_LEASE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(in crate::hosted::live::provider_transport) struct ParkedReceiverLease {
    pub(super) id: u64,
    pub(super) runtime: Option<RuntimeHandle>,
    pub(super) lease: Arc<ReceiverLease>,
}

pub(in crate::hosted::live::provider_transport) enum AcquiredLease {
    Owned(Arc<ReceiverLease>),
    Borrowed(Arc<ReceiverLease>),
}

impl AcquiredLease {
    pub(in crate::hosted::live::provider_transport) fn as_lease(&self) -> &ReceiverLease {
        match self {
            Self::Owned(lease) | Self::Borrowed(lease) => lease,
        }
    }

    pub(in crate::hosted::live::provider_transport) fn into_arc(self) -> Arc<ReceiverLease> {
        match self {
            Self::Owned(lease) | Self::Borrowed(lease) => lease,
        }
    }
}

pub(super) fn next_lease_id() -> u64 {
    NEXT_LEASE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub(super) fn receiver_identity(endpoint: &RuntimeEndpoint) -> crate::Result<String> {
    Ok(format!(
        "{}:{:?}:{:?}",
        endpoint.control()?,
        endpoint.retirement_receiver(),
        endpoint.native_binding()
    ))
}

// formal: blocked — Remove only the matching parked lease. | Tokio lock and map custody | Check the exact recorded lease identifier before removing it under the lock. | hosted::live::provider_transport::ownership::cache::tests::renewal_evicts_only_the_matching_lease_and_preserves_borrowed_idle_slots
pub(super) async fn evict_parked_lease(
    state: &std::sync::Weak<Mutex<TransportState>>,
    key: &(String, String),
    lease_id: u64,
) {
    let Some(state) = state.upgrade() else {
        return;
    };
    let evicted = {
        let mut guard = state.lock().await;
        if guard
            .receiver_leases
            .get(key)
            .is_some_and(|parked| revoked_lease_evictable(lease_id, parked.id))
        {
            guard.receiver_leases.remove(key)
        } else {
            None
        }
    };
    drop(evicted);
}

// formal: blocked — Remove only the matching idle lease. | Tokio lock, map custody and Arc reference count | Check the identifier and exact sole-reference observation under the lock. | hosted::live::provider_transport::ownership::cache::tests::renewal_evicts_only_the_matching_lease_and_preserves_borrowed_idle_slots
pub(super) async fn evict_if_idle(
    state: &Arc<Mutex<TransportState>>,
    key: &(String, String),
    lease_id: u64,
) -> bool {
    let evicted = {
        let mut guard = state.lock().await;
        if guard.receiver_leases.get(key).is_some_and(|parked| {
            idle_lease_evictable(lease_id, parked.id, Arc::strong_count(&parked.lease))
        }) {
            guard.receiver_leases.remove(key)
        } else {
            None
        }
    };
    let was_idle = evicted.is_some();
    drop(evicted);
    was_idle
}

impl ReceiverLease {
    // formal: blocked — Observe current receiver custody. | Tokio task and live authority | Read authority only while the renewal task runs, then use the checked cache gate. | hosted::live::provider_transport::ownership::cache::tests::held_cache_rejects_changed_or_revoked_custody
    pub(super) fn is_live(&self) -> bool {
        let running = !self.renewal.is_finished();
        held_receiver_cache_admitted(running, running.then(|| self.authority.is_current()))
    }
}

// formal: blocked — Preserve the original live negotiation window. | Tokio monotonic clock and Instant arithmetic | Supply the exact remaining nanoseconds to the checked bound. | hosted::live::provider_transport::ownership::cache::tests::attempt_deadline_preserves_the_exact_live_window
pub(super) fn attempt_deadline(
    window: Option<tokio::time::Instant>,
) -> crate::Result<tokio::time::Instant> {
    let now = tokio::time::Instant::now();
    let remaining = window.map(|deadline| deadline.saturating_duration_since(now).as_nanos());
    let nanos = receiver_attempt_nanos(remaining).ok_or_else(negotiation_budget_expired)?;
    Ok(now + Duration::from_nanos(nanos))
}

pub(super) fn negotiation_budget_expired() -> crate::AdapterError {
    crate::AdapterError::Unavailable("file read receiver negotiation budget expired".into())
}

pub(super) struct OwnershipRenewalGuard {
    renewals: Arc<std::sync::Mutex<BTreeMap<RuntimeHandle, usize>>>,
    handle: RuntimeHandle,
}

impl Drop for OwnershipRenewalGuard {
    fn drop(&mut self) {
        let mut guard = self
            .renewals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(count) = guard.get_mut(&self.handle) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                guard.remove(&self.handle);
            }
        }
    }
}

pub(super) struct RevivePreparationGuard {
    active: Arc<std::sync::Mutex<std::collections::BTreeSet<RuntimeHandle>>>,
    handle: RuntimeHandle,
}

impl Drop for RevivePreparationGuard {
    fn drop(&mut self) {
        self.active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.handle);
    }
}

impl TransportState {
    /// A single paired preparation owns lanes for this runtime at a time.
    pub(super) fn reserve_revive_preparation(
        &self,
        handle: RuntimeHandle,
    ) -> crate::Result<RevivePreparationGuard> {
        if !self
            .revive_preparations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(handle.clone())
        {
            return Err(AdapterError::AccessRevoked);
        }
        Ok(RevivePreparationGuard {
            active: self.revive_preparations.clone(),
            handle,
        })
    }

    pub(in crate::hosted::live::provider_transport) fn has_ownership_renewal(
        &self,
        handle: &RuntimeHandle,
    ) -> bool {
        self.ownership_renewals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(handle)
            .is_some_and(|count| *count > 0)
            || crate::hosted::live::sandbox_owner::has_sandbox_owner_scope(handle)
    }

    pub(super) fn track_ownership_renewal(&self, handle: RuntimeHandle) -> OwnershipRenewalGuard {
        let mut guard = self
            .ownership_renewals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard.entry(handle.clone()).or_insert(0) += 1;
        OwnershipRenewalGuard {
            renewals: self.ownership_renewals.clone(),
            handle,
        }
    }

    pub(in crate::hosted::live::provider_transport) fn evict_receiver_leases(
        &mut self,
        handle: &RuntimeHandle,
    ) -> Vec<ParkedReceiverLease> {
        let keys: Vec<_> = self
            .receiver_leases
            .iter()
            .filter(|(_, parked)| {
                parked.runtime.as_ref() == Some(handle) || !parked.lease.is_live()
            })
            .map(|(key, _)| key.clone())
            .collect();
        keys.into_iter()
            .filter_map(|key| self.receiver_leases.remove(&key))
            .collect()
    }
}

impl ProviderHostedControlTransport {
    pub(in crate::hosted::live::provider_transport) async fn acquire_receiver_lease(
        &self,
        endpoint: &RuntimeEndpoint,
        deadline: Option<tokio::time::Instant>,
    ) -> crate::Result<Option<AcquiredLease>> {
        let Some(authority) = current_authority() else {
            return Ok(None);
        };
        let owner = authority.owner();
        owner.validate()?;
        if let Some(reused) = self
            .take_reusable_receiver_lease(endpoint, &authority, &owner)
            .await?
        {
            return Ok(Some(reused));
        }
        Ok(self
            .receiver_lease_with_budget(endpoint, deadline)
            .await?
            .map(|lease| AcquiredLease::Owned(Arc::new(lease))))
    }

    pub(in crate::hosted::live::provider_transport) async fn acquire_receiver_lease_for_control(
        &self,
        endpoint: &RuntimeEndpoint,
        request: &crate::wire::RequestFrame,
    ) -> crate::Result<Option<AcquiredLease>> {
        let deadline = crate::file_receiver_retry::deadline(request)
            .filter(|_| endpoint.retirement_receiver().is_some());
        if matches!(
            request,
            RequestFrame::RuntimeStatus(_)
                | RequestFrame::Browser(crate::BrowserRequest {
                    operation: crate::BrowserOperation::Status,
                    ..
                })
                | RequestFrame::BrowserControl(crate::BrowserControlRequest {
                    command: crate::BrowserControlCommand::Status,
                    ..
                })
        ) {
            return status::acquire(self, endpoint, deadline).await;
        }
        self.acquire_receiver_lease(endpoint, deadline).await
    }

    // formal: blocked — Reuse a receiver only under current custody. | Tokio lock, map entry and live receiver observations | Check the original authority after a matching lease and call the checked cache gate before removing or borrowing it. | hosted::live::provider_transport::ownership::cache::tests::held_cache_rejects_changed_or_revoked_custody
    async fn take_reusable_receiver_lease(
        &self,
        endpoint: &RuntimeEndpoint,
        authority: &Arc<dyn TransportAuthority>,
        owner: &TransportOwner,
    ) -> crate::Result<Option<AcquiredLease>> {
        if !authority.is_current() {
            return Ok(None);
        }
        let key = (owner.agent_id.clone(), receiver_identity(endpoint)?);
        let (reused, stale) = {
            let mut state = self.state.lock().await;
            let mut stale = Vec::new();
            let mut reused = None;
            if let std::collections::btree_map::Entry::Occupied(entry) =
                state.receiver_leases.entry(key)
            {
                let matches = entry
                    .get()
                    .lease
                    .matches(self, endpoint, authority, &owner.agent_id)?;
                if held_receiver_cache_admitted(matches, matches.then(|| authority.is_current())) {
                    reused = Some(AcquiredLease::Owned(entry.remove().lease));
                } else if !entry.get().lease.is_live() {
                    stale.push(entry.remove());
                }
            }
            if reused.is_none() {
                if let Some((handle, _)) = endpoint.native_binding() {
                    let link_key = (handle.clone(), AgentSlot(owner.agent_id.clone()));
                    if let Some(lease) = state
                        .links
                        .get(&link_key)
                        .filter(|link| !link.reader.is_finished() && !link.relay.is_finished())
                        .and_then(|link| link._ownership.as_ref())
                    {
                        let matches = lease.matches(self, endpoint, authority, &owner.agent_id)?;
                        if held_receiver_cache_admitted(
                            matches,
                            matches.then(|| authority.is_current()),
                        ) {
                            reused = Some(AcquiredLease::Borrowed(Arc::clone(lease)));
                        }
                    }
                }
            }
            (reused, stale)
        };
        drop(stale);
        Ok(reused)
    }

    // formal: blocked — Park only a live lease for the current receiver. | Tokio lock, live authority and native state map | After locking, observe endpoint identity only while the lease is still live and use the checked cache gate before inserting it. | hosted::live::provider_transport::ownership::cache::tests::held_cache_rejects_changed_or_revoked_custody
    pub(in crate::hosted::live::provider_transport) async fn park_receiver_lease(
        &self,
        runtime: Option<&RuntimeHandle>,
        endpoint: &RuntimeEndpoint,
        lease: Option<AcquiredLease>,
    ) {
        let Some(AcquiredLease::Owned(lease)) = lease else {
            return;
        };
        if !lease.is_live() {
            return;
        }
        let runtime = runtime
            .cloned()
            .or_else(|| endpoint.native_binding().map(|(handle, _)| handle.clone()));
        let key = lease.cache_key.clone();
        let id = lease.id;
        let (discarded, replaced) = {
            let mut state = self.state.lock().await;
            let live = lease.is_live();
            if !held_receiver_cache_admitted(
                live,
                live.then(|| native_pool::state_matches_endpoint(&state, endpoint)),
            ) {
                (Some(lease), Vec::new())
            } else {
                let mut evicted = Vec::new();
                if state.receiver_leases.len() >= 32 {
                    let dead: Vec<_> = state
                        .receiver_leases
                        .iter()
                        .filter(|(_, parked)| !parked.lease.is_live())
                        .map(|(k, _)| k.clone())
                        .collect();
                    for dead_key in dead {
                        if let Some(removed) = state.receiver_leases.remove(&dead_key) {
                            evicted.push(removed);
                        }
                    }
                }
                if let Some(previous) = state
                    .receiver_leases
                    .insert(key, ParkedReceiverLease { id, runtime, lease })
                {
                    evicted.push(previous);
                }
                (None, evicted)
            }
        };
        drop(discarded);
        drop(replaced);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn attempt_deadline_preserves_the_exact_live_window() {
        let now = tokio::time::Instant::now();
        assert_eq!(
            attempt_deadline(None).unwrap(),
            now + Duration::from_secs(6)
        );
        for (nanos, expected) in [
            (1, 1),
            (2_999_999_999, 2_999_999_999),
            (3_000_000_000, 3_000_000_000),
            (3_000_000_001, 3_000_000_000),
        ] {
            let window = now + Duration::from_nanos(nanos);
            assert_eq!(
                attempt_deadline(Some(window)).unwrap(),
                now + Duration::from_nanos(expected)
            );
        }
        assert!(matches!(
            attempt_deadline(Some(now)),
            Err(AdapterError::Unavailable(_))
        ));
        tokio::time::advance(Duration::from_nanos(1)).await;
        assert!(matches!(
            attempt_deadline(Some(now)),
            Err(AdapterError::Unavailable(_))
        ));
    }

    #[tokio::test]
    async fn renewal_evicts_only_the_matching_lease_and_preserves_borrowed_idle_slots() {
        let state = Arc::new(Mutex::new(TransportState::default()));
        let key = ("agent-fixture".to_owned(), "receiver-fixture".to_owned());
        let authority = crate::owner_protocol::test_support::TestAuthority::new(3);
        let owner = authority.owner();
        let lease = Arc::new(ReceiverLease {
            id: 23,
            cache_key: key.clone(),
            renewal: tokio::spawn(std::future::pending::<()>()),
            _renewal_guard: None,
            authority,
            owner,
            endpoint: RuntimeEndpoint::parse("http://fixture.invalid", "http://peer.invalid")
                .unwrap(),
            state: Arc::downgrade(&state),
            just_confirmed: std::sync::atomic::AtomicBool::new(false),
        });
        state.lock().await.receiver_leases.insert(
            key.clone(),
            ParkedReceiverLease {
                id: 23,
                runtime: None,
                lease: lease.clone(),
            },
        );
        evict_parked_lease(&Arc::downgrade(&state), &key, 22).await;
        assert!(state.lock().await.receiver_leases.contains_key(&key));
        assert!(!evict_if_idle(&state, &key, 23).await);
        evict_parked_lease(&Arc::downgrade(&state), &key, 23).await;
        assert!(!state.lock().await.receiver_leases.contains_key(&key));
        state.lock().await.receiver_leases.insert(
            key.clone(),
            ParkedReceiverLease {
                id: 23,
                runtime: None,
                lease: lease.clone(),
            },
        );
        drop(lease);
        assert!(!evict_if_idle(&state, &key, 22).await);
        assert!(evict_if_idle(&state, &key, 23).await);
        assert!(!state.lock().await.receiver_leases.contains_key(&key));
        assert!(!evict_if_idle(&state, &key, 23).await);
    }

    #[tokio::test]
    async fn held_cache_rejects_changed_or_revoked_custody() {
        let endpoint = RuntimeEndpoint::parse("http://fixture.invalid", "http://peer.invalid")
            .unwrap();
        let transport = ProviderHostedControlTransport::for_retained_opensandbox(
            SandboxClient::new("http://unused.invalid", "fixture-key"),
        )
        .unwrap();
        let current = crate::owner_protocol::test_support::TestAuthority::new(3);
        let authority: Arc<dyn TransportAuthority> = current.clone();
        let other: Arc<dyn TransportAuthority> =
            crate::owner_protocol::test_support::TestAuthority::new(3);
        let owner = authority.owner();
        let key = (owner.agent_id.clone(), receiver_identity(&endpoint).unwrap());
        let lease = Arc::new(ReceiverLease {
            id: 23,
            cache_key: key.clone(),
            renewal: tokio::spawn(std::future::pending::<()>()),
            _renewal_guard: None,
            authority: authority.clone(),
            owner: owner.clone(),
            endpoint: endpoint.clone(),
            state: Arc::downgrade(&transport.state),
            just_confirmed: std::sync::atomic::AtomicBool::new(false),
        });
        transport
            .park_receiver_lease(None, &endpoint, Some(AcquiredLease::Owned(lease.clone())))
            .await;

        assert!(transport
            .take_reusable_receiver_lease(&endpoint, &other, &owner)
            .await
            .unwrap()
            .is_none());
        assert!(transport.state.lock().await.receiver_leases.contains_key(&key));
        let reused = transport
            .take_reusable_receiver_lease(&endpoint, &authority, &owner)
            .await
            .unwrap()
            .unwrap();
        assert!(Arc::ptr_eq(&reused.into_arc(), &lease));
        assert!(!transport.state.lock().await.receiver_leases.contains_key(&key));

        let changed = endpoint.clone()
            .with_native_binding(
                RuntimeHandle::new("stale-runtime"),
                crate::agent_sandbox::native::PodBinding {
                    sandbox_name: "sandbox".into(),
                    sandbox_uid: "sandbox-uid".into(),
                    pod_name: "pod".into(),
                    pod_uid: "pod-uid".into(),
                    pod_ip: "127.0.0.1".parse().unwrap(),
                    runtime_generation: None,
                    runtime_container_id: Some("container".into()),
                    runtime_restart_count: Some(0),
                },
            )
            .with_native_identity(NativeRuntimeIdentity {
                epoch: 1,
                sandbox_id: None,
                request_sha256: None,
            });
        assert!(!native_pool::state_matches_endpoint(&*transport.state.lock().await, &changed));
        transport
            .park_receiver_lease(None, &changed, Some(AcquiredLease::Owned(lease.clone())))
            .await;
        assert!(!transport.state.lock().await.receiver_leases.contains_key(&key));
        assert!(lease.is_live());

        current.revoke();
        assert!(!lease.is_live());
        transport
            .park_receiver_lease(None, &endpoint, Some(AcquiredLease::Owned(lease)))
            .await;
        assert!(!transport.state.lock().await.receiver_leases.contains_key(&key));
    }

}
