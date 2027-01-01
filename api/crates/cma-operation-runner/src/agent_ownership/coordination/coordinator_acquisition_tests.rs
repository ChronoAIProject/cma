use super::*;
use crate::agent_ownership::coordination::{
    receiver_diagnostics::capture_acquisition_refusal, test_support::MemoryOwnershipStore,
    HeartbeatError, Member, RetirementIntent, Settlement,
};

async fn coordinator() -> Arc<OwnershipCoordinator> {
    coordinator_with_policy(MaintenancePolicy::ContainFailures).await
}

async fn coordinator_with_policy(policy: MaintenancePolicy) -> Arc<OwnershipCoordinator> {
    OwnershipCoordinator::register_with_policy(
        Arc::new(MemoryOwnershipStore::at_fixed_time(1)),
        Member {
            instance_id: "owner".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://owner.invalid".into(),
            expires_at_ms: 30_000,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 1,
        },
        false,
        policy,
    )
    .await
    .unwrap()
}

fn token(agent: &AgentId, epoch: u64) -> OwnershipToken {
    OwnershipToken {
        agent_id: agent.clone(),
        instance_id: "owner".into(),
        protocol: PROTOCOL_VERSION,
        epoch,
    }
}

fn install_pending(manager: &OwnershipCoordinator, id: &AgentId) -> Arc<LeaseWrite> {
    let task = LeaseWrite::renewal_with(async { Err(OwnershipError::Stale) });
    manager
        .owned
        .lock()
        .unwrap()
        .entry(id.clone())
        .or_default()
        .acquisition = Some(task.clone());
    task
}

#[tokio::test(start_paused = true)]
async fn drain_retains_existing_custody_and_rejects_uncertain_or_incompatible_acquisitions() {
    let manager = coordinator().await;
    let id = AgentId("agent".into());
    let prior = manager.acquire(&id).await.unwrap().unwrap();
    manager.stop_admission();
    let wrong_operation = OwnershipError::Invalid("acquisition returned another operation".into());
    for (outcome, expected, still_pending) in [
        (WriteOutcome::NotIssued(OwnershipError::Stale), None, false),
        (
            WriteOutcome::NotIssued(OwnershipError::IncompatibleProtocol),
            Some(OwnershipError::IncompatibleProtocol),
            false,
        ),
        (
            WriteOutcome::NotIssued(OwnershipError::Unavailable("refused".into())),
            None,
            false,
        ),
        (
            WriteOutcome::Uncertain(OwnershipError::Unavailable("unknown".into())),
            Some(OwnershipError::Unavailable("unknown".into())),
            true,
        ),
        (
            WriteOutcome::RenewalRefused(OwnershipError::Stale),
            Some(wrong_operation),
            true,
        ),
    ] {
        let pending = install_pending(&manager, &id);
        let result = manager.apply_acquisition(&id, &pending, outcome, None, false);
        assert_eq!(
            result.map(|owner| owner.is_some()),
            expected.map_or(Ok(false), Err)
        );
        assert!(Arc::ptr_eq(&manager.owned().await[0], &prior));
        let owned = manager.owned.lock().unwrap();
        assert_eq!(owned[&id].acquisition.is_some(), still_pending);
        if let Some(current) = &owned[&id].acquisition {
            assert!(Arc::ptr_eq(current, &pending));
        }
        drop(owned);
        assert!(!prior.is_current());
        assert!(manager.local(&id).await.is_none());
        assert!(manager.start_acquisition(&id, Some(&prior)).is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn delayed_acquisition_cannot_publish_with_lost_membership_or_wrong_identity() {
    let manager = coordinator().await;
    let id = AgentId("agt_test".into());
    let started = Instant::now();
    let valid = OwnershipLease {
        token: token(&id, 1),
        expires_at_ms: 15_001,
    };
    for invalid in [
        OwnershipToken {
            agent_id: AgentId("agt_other".into()),
            ..valid.token.clone()
        },
        OwnershipToken {
            instance_id: "other".into(),
            ..valid.token.clone()
        },
        OwnershipToken {
            protocol: PROTOCOL_VERSION + 1,
            ..valid.token.clone()
        },
        token(&id, 0),
    ] {
        let lease = OwnershipLease {
            token: invalid,
            expires_at_ms: 1,
        };
        assert_eq!(
            manager.acquired_deadline(&id, &lease, started, 1),
            Err(OwnershipError::Invalid(
                "acquisition returned an invalid token".into()
            )),
        );
    }
    for (expires_at_ms, now_ms) in [(1, 1), (i64::MAX, -1)] {
        let lease = OwnershipLease {
            expires_at_ms,
            ..valid.clone()
        };
        assert_eq!(
            manager.acquired_deadline(&id, &lease, started, now_ms),
            Err(OwnershipError::Invalid(
                "acquisition returned an invalid duration".into()
            )),
        );
    }

    let pending = install_pending(&manager, &id);
    *manager.member_deadline.lock().unwrap() = started;
    let result = manager.apply_acquisition(
        &id,
        &pending,
        WriteOutcome::Acquired {
            started,
            now_ms: 1,
            lease: Some(valid.clone()),
        },
        None,
        true,
    );
    assert!(result.unwrap().is_none());
    assert!(manager.local(&id).await.is_none());
    let retained = {
        let owned = manager.owned.lock().unwrap();
        assert!(owned[&id].acquisition.is_none());
        owned[&id].authority.clone().unwrap()
    };
    assert_eq!(&retained.token, &valid.token);
    assert!(retained.retirement_pending());
    // A later healthy heartbeat cannot publish this discarded acquisition.
    let renewed = started + Duration::from_secs(15);
    *manager.member_deadline.lock().unwrap() = renewed;
    assert!(manager.is_ready());
    assert_eq!(retained.renew_until(renewed), Err(OwnershipError::Stale));
    assert!(retained.is_unpublished());
    assert!(!retained.can_start_prompt());
    assert!(manager.local(&id).await.is_none());
    assert_eq!(retained.run(async {}).await, Err(OwnershipError::Stale));
}

#[tokio::test(start_paused = true)]
async fn stale_acquisition_results_do_not_replace_pending_or_newer_epoch_custody() {
    let manager = coordinator().await;
    let id = AgentId("agt_test".into());
    let started = Instant::now();
    let until = started + Duration::from_secs(1);
    let foreign = AgentId("agt_foreign".into());
    let reconciled = WriteOutcome::ReconciledAcquisition(Some(token(&foreign, 2)));
    assert_eq!(
        manager.join_replaced_renewal(&id, &reconciled, until).await,
        Err(OwnershipError::Invalid(
            "acquisition returned an invalid token".into(),
        )),
    );
    let expired_grant = WriteOutcome::Acquired {
        started,
        now_ms: 22,
        lease: Some(OwnershipLease {
            token: token(&id, 2),
            expires_at_ms: 22,
        }),
    };
    assert_eq!(
        manager
            .join_replaced_renewal(&id, &expired_grant, until)
            .await,
        Err(OwnershipError::Invalid(
            "acquisition returned an invalid duration".into(),
        )),
    );
    assert_eq!(
        manager
            .join_replaced_renewal(
                &id,
                &WriteOutcome::ReconciledAcquisition(Some(token(&id, 2))),
                until,
            )
            .await,
        Ok(()),
    );

    let obsolete = install_pending(&manager, &id);
    let pending = install_pending(&manager, &id);
    assert!(matches!(
        manager.apply_acquisition(
            &id,
            &obsolete,
            WriteOutcome::ReconciledAcquisition(None),
            None,
            true
        ),
        Err(OwnershipError::Stale)
    ));
    assert!(Arc::ptr_eq(
        manager.owned.lock().unwrap()[&id]
            .acquisition
            .as_ref()
            .unwrap(),
        &pending
    ));

    let authority = Authority::unpublished(token(&id, 3), manager.store.clone(), manager.policy);
    manager
        .owned
        .lock()
        .unwrap()
        .get_mut(&id)
        .unwrap()
        .authority = Some(authority.clone());
    assert!(manager
        .apply_acquisition(
            &id,
            &pending,
            WriteOutcome::ReconciledAcquisition(Some(token(&id, 2))),
            None,
            true,
        )
        .unwrap()
        .is_none());
    assert!(Arc::ptr_eq(
        manager.owned.lock().unwrap()[&id]
            .authority
            .as_ref()
            .unwrap(),
        &authority
    ));

    let pending = install_pending(&manager, &id);
    let mut newer_receiver = CleanupState {
        settlement: Some(Settlement::Superseded { newer_epoch: 5 }),
        ..CleanupState::default()
    };
    assert!(manager
        .apply_acquisition(
            &id,
            &pending,
            WriteOutcome::ReconciledAcquisition(Some(token(&id, 3))),
            Some(&mut newer_receiver),
            true,
        )
        .unwrap()
        .is_none());
    assert!(Arc::ptr_eq(
        manager.owned.lock().unwrap()[&id]
            .authority
            .as_ref()
            .unwrap(),
        &authority
    ));

    let pending = install_pending(&manager, &id);
    let mut cleanup = CleanupState {
        settlement: Some(Settlement::Superseded { newer_epoch: 5 }),
        ..CleanupState::default()
    };
    assert!(manager
        .apply_acquisition(
            &id,
            &pending,
            WriteOutcome::ReconciledAcquisition(Some(token(&id, 4))),
            Some(&mut cleanup),
            false,
        )
        .unwrap()
        .is_none());
    assert!(!manager.owned.lock().unwrap().contains_key(&id));
    assert_eq!(
        cleanup.settlement,
        Some(Settlement::Superseded { newer_epoch: 5 })
    );

    let pending = install_pending(&manager, &id);
    assert!(manager
        .apply_acquisition(
            &id,
            &pending,
            WriteOutcome::ReconciledAcquisition(Some(token(&id, 5))),
            Some(&mut cleanup),
            false,
        )
        .unwrap()
        .is_none());
    let retained = manager.owned.lock().unwrap()[&id]
        .authority
        .clone()
        .unwrap();
    assert_eq!(retained.token.epoch, 5);
    assert!(retained.is_unpublished());
}

#[tokio::test(start_paused = true)]
async fn pending_lease_work_defers_preflight_only_until_settlement_can_run() {
    let manager = coordinator().await;
    let id = AgentId("agt_pending".into());
    let (release, wait) = tokio::sync::oneshot::channel();
    let pending = LeaseWrite::renewal_with(async move {
        let _ = wait.await;
        Err(OwnershipError::Stale)
    });
    manager
        .owned
        .lock()
        .unwrap()
        .entry(id.clone())
        .or_default()
        .acquisition = Some(pending.clone());
    assert!(manager.new_acquisition_deferred(&id));
    release.send(()).unwrap();
    pending
        .join_until(Instant::now() + Duration::from_secs(1))
        .await
        .unwrap();
    assert!(!manager.new_acquisition_deferred(&id));
}

#[tokio::test(start_paused = true)]
async fn relay_wait_is_bounded_and_never_starts_another_grant_or_holds_up_drain() {
    let manager = coordinator().await;
    let id = AgentId("agt_waiting".into());
    let held = manager.agent_acquisitions.try_lock(&id).unwrap();
    let waiting = manager.acquire_for_relay(&id);
    tokio::pin!(waiting);
    assert!(futures_util::poll!(&mut waiting).is_pending());
    assert!(manager.acquisition.try_write().is_ok());
    tokio::time::advance(Duration::from_millis(STORE_DEADLINE_MS + 1)).await;
    assert!(waiting.await.unwrap().is_none());
    assert!(manager.store.owner(&id).await.unwrap().is_none());
    let pending = manager.acquire_for_relay(&id);
    tokio::pin!(pending);
    assert!(futures_util::poll!(&mut pending).is_pending());
    manager.stop_admission();
    drop(held);
    assert!(pending.await.unwrap().is_none());
    assert!(manager.owned.lock().unwrap().is_empty());
    assert!(manager.store.owner(&id).await.unwrap().is_none());
}

#[tokio::test(start_paused = true)]
async fn acquisition_defers_under_contention_and_does_not_spend_capacity_on_a_refusal() {
    let manager = coordinator().await;
    let id = AgentId("agt_test".into());
    let other = AgentId("agt_other".into());
    let lock = manager.acquisition.write().await;
    assert!(manager.acquire(&id).await.unwrap().is_none());
    assert!(manager.owned.lock().unwrap().is_empty());
    drop(lock);

    let agent_lock = manager.agent_acquisitions.try_lock(&id).unwrap();
    assert!(manager.acquire(&id).await.unwrap().is_none());
    assert!(manager.owned.lock().unwrap().is_empty());
    drop(agent_lock);

    manager.skipped_heartbeats.store(1, Ordering::Release);
    assert!(manager.acquire(&id).await.unwrap().is_none());
    assert!(manager.start_acquisition(&id, None).is_none());
    manager.skipped_heartbeats.store(0, Ordering::Release);

    let pending = install_pending(&manager, &id);
    assert!(manager.start_acquisition(&other, None).is_none());
    for error in [
        OwnershipError::Stale,
        OwnershipError::Unavailable("fixture".into()),
    ] {
        let result = manager.apply_acquisition(
            &id,
            &pending,
            WriteOutcome::NotIssued(error.clone()),
            None,
            true,
        );
        match &error {
            OwnershipError::Unavailable(_) => assert!(result.unwrap().is_none()),
            error => assert!(matches!(result, Err(found) if found == *error)),
        }
        assert!(manager.owned.lock().unwrap().is_empty());
        if error == OwnershipError::Stale {
            manager
                .owned
                .lock()
                .unwrap()
                .entry(id.clone())
                .or_default()
                .acquisition = Some(pending.clone());
        }
    }
    assert!(manager.acquire(&other).await.unwrap().is_some());
}

#[tokio::test(start_paused = true)]
async fn an_expired_acquisition_is_retained_only_for_settlement() {
    let manager = coordinator().await;
    let id = AgentId("agt_expired".into());
    let pending = install_pending(&manager, &id);
    let started = Instant::now();
    tokio::time::advance(Duration::from_secs(1)).await;
    let lease = OwnershipLease {
        token: token(&id, 4),
        expires_at_ms: 500,
    };
    assert!(manager
        .apply_acquisition(
            &id,
            &pending,
            WriteOutcome::Acquired {
                started,
                now_ms: 1,
                lease: Some(lease.clone())
            },
            None,
            true,
        )
        .unwrap()
        .is_none());
    let retained = manager.owned().await.pop().unwrap();
    assert_eq!(retained.token, lease.token);
    assert!(!retained.is_current());
    assert!(retained.retirement_pending());

    let pending = install_pending(&manager, &id);
    let mut cleanup = CleanupState::default();
    assert!(manager
        .apply_acquisition(
            &id,
            &pending,
            WriteOutcome::ReconciledAcquisition(None),
            Some(&mut cleanup),
            true,
        )
        .unwrap()
        .is_none());
    assert_eq!(manager.owned().await.len(), 1);
    let pending = install_pending(&manager, &id);
    cleanup.settlement = Some(Settlement::Released);
    assert!(manager
        .apply_acquisition(
            &id,
            &pending,
            WriteOutcome::ReconciledAcquisition(None),
            Some(&mut cleanup),
            true,
        )
        .unwrap()
        .is_none());
    assert!(manager.owned().await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn retirement_completion_retains_the_slot_of_a_pending_acquisition() {
    let manager = coordinator().await;
    let id = AgentId("agt_retiring".into());
    let retired = manager.acquire(&id).await.unwrap().unwrap();
    retired
        .begin_retirement(RetirementIntent::Cooperative)
        .unwrap();
    let pending = install_pending(&manager, &id);
    let settlement = Settlement::Superseded { newer_epoch: 81 };

    {
        let mut cleanup = retired.cleanup.lock().await;
        manager
            .complete_retirement(&retired, &mut cleanup, settlement)
            .await;
        assert_eq!(cleanup.settlement, Some(settlement));
        let owned = manager.owned.lock().unwrap();
        let slot = owned.get(&id).unwrap();
        assert!(slot.owns(&retired));
        assert!(Arc::ptr_eq(slot.acquisition.as_ref().unwrap(), &pending));
    }

    let unused = Authority::new(retired.token.clone(), Instant::now());
    let mut unused_cleanup = CleanupState::default();
    manager
        .complete_retirement(&unused, &mut unused_cleanup, settlement)
        .await;
    assert_eq!(unused_cleanup.settlement, Some(settlement));
    let owned = manager.owned.lock().unwrap();
    let slot = owned.get(&id).unwrap();
    assert!(slot.owns(&retired));
    assert!(Arc::ptr_eq(slot.acquisition.as_ref().unwrap(), &pending));
}

#[tokio::test(start_paused = true)]
async fn acquired_grant_is_retained_for_each_publication_refusal() {
    for (blocked, expected) in [
        ("none", None),
        ("no deadline", Some("publication_deadline_unconfirmed")),
        (
            "no deadline and disabled",
            Some("publication_deadline_unconfirmed"),
        ),
        ("publication disabled", Some("publication_not_allowed")),
        ("owner expired", Some("publication_owner_deadline")),
        ("both expired", Some("publication_owner_deadline")),
        ("member expired", Some("publication_member_deadline")),
        ("draining", Some("publication_draining")),
        ("failed", Some("publication_coordinator_failed")),
        ("dependency held", Some("publication_dependency_hold")),
        ("heartbeat skipped", Some("publication_heartbeat_skipped")),
    ] {
        let manager = coordinator().await;
        let id = AgentId("agt_test".into());
        let granted = token(&id, 1);
        let pending = install_pending(&manager, &id);
        let observed = Instant::now();
        match blocked {
            "none" => {
                *manager.member_deadline.lock().unwrap() = observed + Duration::from_millis(1);
            }
            "member expired" | "both expired" => {
                *manager.member_deadline.lock().unwrap() = observed
            }
            "draining" => manager.stop_admission(),
            "failed" => manager.fail().await,
            "dependency held" => manager.hold_new_ownership(true),
            "heartbeat skipped" => manager.skipped_heartbeats.store(1, Ordering::Release),
            _ => (),
        }
        let outcome = if matches!(blocked, "no deadline" | "no deadline and disabled") {
            WriteOutcome::ReconciledAcquisition(Some(granted.clone()))
        } else {
            let started = if matches!(blocked, "owner expired" | "both expired") {
                observed - Duration::from_millis(1)
            } else {
                observed
            };
            WriteOutcome::Acquired {
                started,
                now_ms: 1,
                lease: Some(OwnershipLease {
                    token: granted.clone(),
                    expires_at_ms: 2,
                }),
            }
        };
        let (published, refusal) = capture_acquisition_refusal(async {
            manager.apply_acquisition(
                &id,
                &pending,
                outcome,
                None,
                !matches!(blocked, "publication disabled" | "no deadline and disabled"),
            )
        })
        .await;
        assert_eq!(refusal, expected, "{blocked}");
        let published = published.unwrap();
        let owned = manager.owned.lock().unwrap();
        let retained = owned[&id].authority.as_ref().unwrap();
        assert_eq!(retained.token, granted, "{blocked}");
        assert!(owned[&id].acquisition.is_none(), "{blocked}");
        if blocked == "none" {
            assert!(Arc::ptr_eq(published.as_ref().unwrap(), retained));
            assert_eq!(
                retained.established_deadline(),
                Some(observed + Duration::from_millis(1))
            );
        } else {
            assert!(published.is_none(), "{blocked}");
            assert!(retained.is_unpublished(), "{blocked}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn observed_owner_can_join_a_confirmed_grant_after_the_first_waiter_left() {
    for (stale, overlap) in [(false, false), (true, false), (false, true), (true, true)] {
        let manager = coordinator().await;
        let id = AgentId("agt_addressed".into());
        let write = manager.start_acquisition(&id, None).unwrap();
        let outcome = write
            .join_until(Instant::now() + Duration::from_secs(1))
            .await
            .unwrap();
        assert!(matches!(
            outcome,
            WriteOutcome::Acquired { lease: Some(_), .. }
        ));
        let mut observed = manager.store.owner(&id).await.unwrap().unwrap().token;
        assert!(manager.local(&id).await.is_none());
        if stale {
            observed.epoch += 1;
        }
        let held = overlap.then(|| manager.agent_acquisitions.try_lock(&id).unwrap());
        let joining = manager.acquire_observed_owner(&id, &observed, "fixture");
        tokio::pin!(joining);
        if overlap {
            assert!(futures_util::poll!(&mut joining).is_pending());
            assert!(manager.acquisition.try_write().is_ok());
        }
        drop(held);
        let joined = joining.await.unwrap();
        let current = manager.store.owner(&id).await.unwrap().unwrap();
        assert_eq!(current.token.epoch, 1);
        if stale {
            assert!(joined.is_none());
            assert!(manager.local(&id).await.is_none());
        } else {
            let joined = joined.expect("current confirmed grant should remain usable");
            assert_eq!(joined.token, observed);
            assert!(Arc::ptr_eq(&joined, &manager.local(&id).await.unwrap()));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn joining_an_abandoned_store_write_keeps_its_epoch_for_cleanup() {
    let manager = coordinator().await;
    let id = AgentId("agt_abandoned".into());
    let _abandoned = manager.start_acquisition(&id, None).unwrap();
    assert!(manager.acquire(&id).await.unwrap().is_none());
    let retained = manager.owned().await.pop().unwrap();
    let stored = manager.store.owner(&id).await.unwrap().unwrap();
    assert_eq!(retained.token, stored.token);
    assert!(retained.retirement_pending());
    assert!(manager.local(&id).await.is_none());
    assert!(!retained.is_current());
    assert!(manager
        .start_acquisition(&AgentId("agt_other".into()), Some(&retained))
        .is_none());
}

#[tokio::test(start_paused = true)]
async fn membership_loss_stops_new_acquisition_without_dropping_existing_custody() {
    for disposition in ["expired", "draining", "failed"] {
        let manager = coordinator().await;
        let id = AgentId("agt_existing".into());
        let retained = manager.acquire(&id).await.unwrap().unwrap();
        match disposition {
            "expired" => *manager.member_deadline.lock().unwrap() = Instant::now(),
            "draining" => manager.draining.store(true, Ordering::Release),
            "failed" => {
                manager.failed.send_replace(true);
            }
            _ => unreachable!(),
        }
        assert!(manager.start_acquisition(&id, Some(&retained)).is_none());
        assert!(matches!(
            manager.acquire(&id).await,
            Err(OwnershipError::Stale)
        ));
        assert!(Arc::ptr_eq(&manager.owned().await[0], &retained));
        assert_eq!(
            manager.store.owner(&id).await.unwrap().unwrap().token,
            retained.token
        );
    }
}

struct BlockingFirstAgentStore {
    inner: Arc<MemoryOwnershipStore>,
    blocked_agent: AgentId,
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl OwnershipStore for BlockingFirstAgentStore {
    async fn register(
        &self,
        member: Member,
    ) -> Result<crate::agent_ownership::coordination::Membership, OwnershipError> {
        self.inner.register(member).await
    }
    async fn heartbeat(
        &self,
        id: &str,
        draining: bool,
    ) -> Result<crate::agent_ownership::coordination::Membership, OwnershipError> {
        self.inner.heartbeat(id, draining).await
    }
    async fn heartbeat_until(
        &self,
        id: &str,
        until: tokio::time::Instant,
    ) -> Result<crate::agent_ownership::coordination::Membership, HeartbeatError> {
        self.inner.heartbeat_until(id, until).await
    }

    async fn membership(&self) -> Result<crate::agent_ownership::coordination::Membership, OwnershipError> {
        self.inner.membership().await
    }
    async fn owner(&self, id: &AgentId) -> Result<Option<OwnershipLease>, OwnershipError> {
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
        let granted = self.inner.acquire(id, instance).await?;
        if *id == self.blocked_agent {
            self.entered.notify_one();
            self.release.notified().await;
        }
        Ok(granted)
    }
    async fn renew(&self, token: &OwnershipToken) -> Result<OwnershipLease, OwnershipError> {
        self.inner.renew(token).await
    }
    async fn release(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.inner.release(token).await
    }
    async fn record_receiver_failure(
        &self,
        token: &OwnershipToken,
        failure: crate::agent_ownership::coordination::OwnershipFailure,
    ) -> Result<(), OwnershipError> {
        self.inner.record_receiver_failure(token, failure).await
    }
    async fn check(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.inner.check(token).await
    }
}

#[tokio::test]
async fn distinct_agents_acquire_concurrently_without_blocking_each_other_and_fire_wake() {
    let agent_a = AgentId("agt_slow".into());
    let agent_b = AgentId("agt_fast".into());
    let store = Arc::new(BlockingFirstAgentStore {
        inner: Arc::new(MemoryOwnershipStore::default()),
        blocked_agent: agent_a.clone(),
        entered: tokio::sync::Notify::new(),
        release: tokio::sync::Notify::new(),
    });
    let manager = OwnershipCoordinator::register_with_policy(
        store.clone(),
        Member {
            instance_id: "owner".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://owner.invalid".into(),
            expires_at_ms: 30_000,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 4,
        },
        false,
        MaintenancePolicy::ContainFailures,
    )
    .await
    .unwrap();
    let woken = Arc::new(std::sync::Mutex::new(Vec::new()));
    let woken_sink = Arc::clone(&woken);
    manager.install_acquired_wake(Arc::new(move |id| {
        woken_sink.lock().unwrap().push(id.clone());
    }));

    let task_a = tokio::spawn({
        let manager = Arc::clone(&manager);
        let agent_a = agent_a.clone();
        async move { manager.acquire(&agent_a).await }
    });
    store.entered.notified().await;

    // A second attempt for the SAME agent defers while A is in flight...
    assert!(manager.acquire(&agent_a).await.unwrap().is_none());
    // A relay that already saw the committed owner must not treat the gap
    // before local publication as a refusal.
    let observed = store.owner(&agent_a).await.unwrap().unwrap().token;
    let control = manager.acquire_observed_owner(&agent_a, &observed, "fixture");
    tokio::pin!(control);
    assert!(futures_util::poll!(&mut control).is_pending());
    // ...while a DISTINCT agent acquires immediately without blocking on A!
    let authority_b = tokio::time::timeout(Duration::from_secs(1), manager.acquire(&agent_b))
        .await
        .expect("distinct agent acquisition must not wait for unrelated agent")
        .unwrap()
        .expect("agent B must acquire immediately");
    assert_eq!(authority_b.token.agent_id, agent_b);
    assert_eq!(
        woken.lock().unwrap().as_slice(),
        std::slice::from_ref(&agent_b)
    );

    store.release.notify_one();
    let authority_a = task_a.await.unwrap().unwrap().unwrap();
    let joined = control.await.unwrap().unwrap();
    assert!(Arc::ptr_eq(&authority_a, &joined));
    assert_eq!(authority_a.token.agent_id, agent_a);
    assert_eq!(
        woken.lock().unwrap().as_slice(),
        &[agent_b, agent_a.clone()]
    );
}

#[tokio::test(start_paused = true)]
async fn late_grants_need_a_confirmed_local_lease_for_both_commands_and_relays() {
    for path in ["maintenance", "relay", "command"] {
        for outcome in [
            "confirmed",
            "cancelled",
            "released",
            "unavailable",
            "new_epoch",
            "draining",
            "expired",
        ] {
            let id = AgentId("agt_late".into());
            let store = Arc::new(BlockingFirstAgentStore {
                inner: Arc::new(MemoryOwnershipStore::at_fixed_time(1)),
                blocked_agent: id.clone(),
                entered: tokio::sync::Notify::new(),
                release: tokio::sync::Notify::new(),
            });
            let manager = OwnershipCoordinator::register_with_policy(
                store.clone(),
                Member {
                    instance_id: "owner".into(),
                    protocol: PROTOCOL_VERSION,
                    relay_address: "http://owner.invalid".into(),
                    expires_at_ms: 30_000,
                    draining: false,
                    owned_agents: 0,
                    max_owned_agents: 1,
                },
                false,
                MaintenancePolicy::ContainFailures,
            )
            .await
            .unwrap();
            {
                let first = manager.acquire(&id);
                tokio::pin!(first);
                assert!(futures_util::poll!(&mut first).is_pending());
                store.entered.notified().await;
                if outcome != "cancelled" {
                    assert!(first.await.unwrap().is_none());
                }
            }
            let write = manager.owned.lock().unwrap()[&id]
                .acquisition
                .clone()
                .unwrap();
            store.release.notify_one();
            write
                .join_until(Instant::now() + Duration::from_millis(50))
                .await
                .unwrap();
            let granted = store.owner(&id).await.unwrap().unwrap();
            assert_eq!(granted.token.epoch, 1);
            assert!(manager.local(&id).await.is_none());
            match outcome {
                "released" | "new_epoch" => {
                    store.inner.release(&granted.token).await.unwrap();
                    if outcome == "new_epoch" {
                        let next = store.inner.acquire(&id, "owner").await.unwrap().unwrap();
                        assert!(next.token.epoch > granted.token.epoch);
                    }
                }
                "unavailable" => store.inner.partition(true),
                "draining" => manager.stop_admission(),
                "expired" => {
                    tokio::time::advance(Duration::from_secs(16)).await;
                    *manager.member_deadline.lock().unwrap() =
                        Instant::now() + Duration::from_secs(3);
                }
                _ => {}
            }
            let result = match path {
                "maintenance" => {
                    manager.poll_acquisitions().await.unwrap();
                    Ok(manager.local(&id).await)
                }
                "relay" => manager.acquire_for_relay(&id).await,
                _ => manager.acquire(&id).await,
            };
            if outcome == "confirmed" {
                let local = result.unwrap().expect("confirmed late grant must publish");
                assert_eq!(local.token, granted.token);
                assert!(Arc::ptr_eq(&local, &manager.local(&id).await.unwrap()));
                assert_eq!(
                    store.owner(&id).await.unwrap().unwrap().token,
                    granted.token
                );
            } else {
                assert!(!matches!(result, Ok(Some(_))), "{outcome}");
                assert!(manager.local(&id).await.is_none(), "{outcome}");
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn wrong_parent_does_not_join_or_consume_a_pending_acquisition() {
    for policy in [MaintenancePolicy::Legacy, MaintenancePolicy::ContainFailures] {
        let manager = coordinator_with_policy(policy).await;
        let id = AgentId("agent".into());
        let target = manager.store.placement_target(&id).await.unwrap().unwrap();
        let pending = manager.start_acquisition_for(&id, None, Some(&target)).unwrap();
        let wrong = AgentPlacementTarget {
            agent_id: id.clone(),
            sandbox_id: cma_types::SandboxId("other-parent".into()),
        };
        assert!(manager.acquire_target(&wrong).await.unwrap().is_none());
        let slots = manager.owned.lock().unwrap();
        let slot = slots.get(&id).unwrap();
        assert!(slot.authority.is_none());
        assert!(Arc::ptr_eq(slot.acquisition.as_ref().unwrap(), &pending));
    }
}
