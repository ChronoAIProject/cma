use super::super::{HeartbeatError, Membership};
use super::*;

type BoundedHeartbeat =
    Result<Result<(Instant, Membership), HeartbeatError>, tokio::time::error::Elapsed>;

pub(super) struct RenewalHeartbeat {
    pub(super) started: Instant,
    pub(super) member_deadline: Instant,
    pub(super) membership: Membership,
}

impl OwnershipCoordinator {
    /// Run one legacy maintenance tick, distinguishing a confirmed renewal
    /// (`Ok(Some(hints))`) from a skipped heartbeat tick (`Ok(None)`).
    pub async fn maintain_legacy_confirmed(
        &self,
    ) -> Result<Option<Vec<Arc<Authority>>>, OwnershipError> {
        let _maintenance = self.maintenance.lock().await;
        let result = self.maintain_inner().await;
        if result.is_err() {
            self.fail().await;
        }
        result
    }

    pub(super) async fn refresh_membership(
        &self,
    ) -> Result<Option<RenewalHeartbeat>, OwnershipError> {
        if !self.is_ready() {
            return Err(self.maintenance_error("member_readiness", None, OwnershipError::Stale));
        }
        let started = Instant::now();
        let established_deadline = *self.member_deadline.lock().unwrap();
        let store_until = started + Duration::from_millis(STORE_DEADLINE_MS);
        let heartbeat = tokio::time::timeout_at(
            store_until,
            self.store
                .heartbeat_sample_until(&self.instance_id, store_until.min(established_deadline)),
        );
        let heartbeat = tokio::time::timeout_at(established_deadline, heartbeat)
            .await
            .map_err(|_| {
                self.maintenance_error("member_local_deadline", None, OwnershipError::Stale)
            })?;
        // Preserve the earlier local-lease boundary when the store's own timer wins.
        if established_deadline < store_until
            && Instant::now() >= established_deadline
            && matches!(heartbeat, Ok(Err(HeartbeatError::Deadline)))
        {
            return Err(self.maintenance_error(
                "member_local_deadline",
                None,
                OwnershipError::Stale,
            ));
        }
        // Neither membership nor any authority is extended by a skipped tick.
        let Some((sample_started, membership)) = self.heartbeat_membership(heartbeat)? else {
            return Ok(None);
        };
        membership
            .require_compatible()
            .map_err(|error| self.maintenance_error("member_protocol", None, error))?;
        let member = membership
            .members
            .iter()
            .find(|member| member.instance_id == self.instance_id)
            .ok_or_else(|| self.maintenance_error("member_lookup", None, OwnershipError::Stale))?;
        if member.draining {
            return Err(self.maintenance_error("member_drain", None, OwnershipError::Stale));
        }
        let member_deadline = deadline(sample_started, membership.now_ms, member.expires_at_ms)
            .map_err(|error| self.maintenance_error("member_store_deadline", None, error))?;
        {
            let mut current = self.member_deadline.lock().unwrap();
            if *current <= Instant::now() || self.is_draining() || *self.failed.borrow() {
                return Err(self.maintenance_error(
                    "member_local_deadline",
                    None,
                    OwnershipError::Stale,
                ));
            }
            self.publish_membership(sample_started, &membership, member_deadline)?;
            *current = member_deadline;
        }
        Ok(Some(RenewalHeartbeat {
            started: sample_started,
            member_deadline,
            membership,
        }))
    }

    /// Returns None to skip one tick after a transient heartbeat failure.
    ///
    /// Skipping extends neither the member deadline nor any Agent authority:
    /// each keeps its existing store-derived deadline and simply runs out if
    /// the store stays unavailable. Takeover still requires durable expiry.
    pub(super) fn heartbeat_membership(
        &self,
        heartbeat: BoundedHeartbeat,
    ) -> Result<Option<(Instant, Membership)>, OwnershipError> {
        let (reason, error) = match heartbeat {
            Ok(Ok(sample)) => {
                self.skipped_heartbeats.store(0, Ordering::Release);
                return Ok(Some(sample));
            }
            Err(_) | Ok(Err(HeartbeatError::Deadline)) => {
                ("heartbeat_call_timeout", deadline_exceeded())
            }
            Ok(Err(HeartbeatError::Store(error @ OwnershipError::Unavailable(_)))) => {
                ("heartbeat_store_unavailable", error)
            }
            Ok(Err(HeartbeatError::Store(error))) => {
                return Err(self.maintenance_error("member_heartbeat", None, error));
            }
        };
        // Only established, serving membership may wait for the next tick.
        // Drain, process failure and local expiry keep their fatal result;
        // is_ready() already refuses at or after the member deadline.
        if !self.is_ready() {
            let member_deadline = *self.member_deadline.lock().unwrap();
            let observed_at = Instant::now();
            let draining = self.draining.load(Ordering::Acquire);
            let failed = *self.failed.borrow();
            let prior_skipped_ticks = self.skipped_heartbeats.load(Ordering::Acquire);
            let remaining = member_deadline.saturating_duration_since(observed_at);
            tracing::error!(
                stage = "member_heartbeat",
                scope = "process",
                outcome = "fatal",
                reason,
                draining,
                failed,
                prior_skipped_ticks,
                member_remaining_ms = u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX),
                member_deadline_elapsed = observed_at >= member_deadline,
                "Unavailable member heartbeat cannot skip maintenance"
            );
            return Err(self.maintenance_error("member_heartbeat", None, error));
        }
        let remaining = self
            .member_deadline
            .lock()
            .unwrap()
            .saturating_duration_since(Instant::now());
        let consecutive = self.skipped_heartbeats.fetch_add(1, Ordering::AcqRel) + 1;
        metrics::counter!("cma_agent_ownership_heartbeat_skips_total", "reason" => reason)
            .increment(1);
        use sha2::{Digest, Sha256};
        let instance_sha256 = format!("{:x}", Sha256::digest(self.instance_id.as_bytes()));
        tracing::warn!(stage = "member_heartbeat", scope = "process", reason,
            outcome = "skipped_tick", consecutive,
            member_remaining_ms = u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX),
            %instance_sha256, "Unavailable member heartbeat skipped one maintenance tick");
        Ok(None)
    }
}

/// A store-confirmed membership view and its conservative monotonic expiry.
#[derive(Debug, Clone)]
pub struct ConfirmedMembership {
    pub sequence: u64,
    pub routing_generation: u64,
    pub membership: Membership,
    pub sample_started_at: Instant,
    pub valid_until: Instant,
}

/// Placement is usable only until the latest confirmed view expires.
#[derive(Debug, Clone)]
pub enum MembershipUpdate {
    Confirmed(ConfirmedMembership),
    Unavailable {
        sequence: u64,
        routing_generation: u64,
    },
}

impl MembershipUpdate {
    fn counters(&self) -> (u64, u64) {
        match self {
            Self::Confirmed(view) => (view.sequence, view.routing_generation),
            Self::Unavailable {
                sequence,
                routing_generation,
            } => (*sequence, *routing_generation),
        }
    }
}

impl OwnershipCoordinator {
    pub fn subscribe_membership(&self) -> watch::Receiver<MembershipUpdate> {
        self.membership_updates.subscribe()
    }

    /// Coalesce refresh requests while a store call or renewal is in flight.
    pub fn request_membership_refresh(&self) {
        self.membership_refresh.notify_one();
    }

    /// Wait for the next coalesced refresh request from a membership consumer.
    pub async fn membership_refresh_requested(&self) {
        self.membership_refresh.notified().await;
    }

    /// Withdraw an expired view without extending any local or durable lease.
    pub fn expire_membership_view(&self) {
        let _deadline = self.member_deadline.lock().unwrap();
        let expired = matches!(&*self.membership_updates.borrow(),
            MembershipUpdate::Confirmed(view) if Instant::now() >= view.valid_until);
        if expired {
            self.withdraw_membership();
        }
    }

    /// Refresh placement from the store without renewing membership or custody.
    pub async fn refresh_membership_view(&self) -> Result<(), OwnershipError> {
        let started = Instant::now();
        let current = *self.member_deadline.lock().unwrap();
        let until = current.min(started + Duration::from_millis(STORE_DEADLINE_MS));
        if started >= until || self.is_draining() || *self.failed.borrow() {
            return Err(OwnershipError::Stale);
        }
        let membership = tokio::time::timeout_at(until, self.store.membership())
            .await
            .map_err(|_| deadline_exceeded())??;
        let current = self.member_deadline.lock().unwrap();
        if *current <= Instant::now() || self.is_draining() || *self.failed.borrow() {
            return Err(OwnershipError::Stale);
        }
        if started < *self.membership_sample_started.lock().unwrap() {
            return Ok(());
        }
        self.live_member_expiry(&membership)?;
        // A read cannot renew membership. Publication already bounds the view
        // by every live member, withdrawing it if this read arrived too late.
        self.publish_membership(started, &membership, *current)
    }

    // Call with the member deadline locked so a delayed success cannot undo drain.
    pub(super) fn publish_membership(
        &self,
        sample_started_at: Instant,
        membership: &Membership,
        member_deadline: Instant,
    ) -> Result<(), OwnershipError> {
        let mut previous_started = self.membership_sample_started.lock().unwrap();
        if sample_started_at < *previous_started {
            return Ok(());
        }
        membership.require_compatible()?;
        let mut live_ids = std::collections::BTreeSet::new();
        for member in membership
            .members
            .iter()
            .filter(|member| member.is_live(membership.now_ms))
        {
            if !live_ids.insert(&member.instance_id) {
                return Err(OwnershipError::Invalid(
                    "duplicate live member incarnation".into(),
                ));
            }
        }
        let eligible = eligible_ids(membership);
        let mut valid_until = member_deadline;
        for member in eligible_members(membership) {
            let remaining = member
                .expires_at_ms
                .checked_sub(membership.now_ms)
                .ok_or(OwnershipError::Stale)?;
            let expires = sample_started_at
                .checked_add(Duration::from_millis(remaining as u64))
                .ok_or(OwnershipError::Stale)?;
            valid_until = valid_until.min(expires);
        }
        *previous_started = sample_started_at;
        self.membership_updates.send_modify(|update| {
            let (sequence, routing_generation) = update.counters();
            let now = Instant::now();
            let (was_confirmed, expired) = match update {
                MembershipUpdate::Confirmed(view) => (true, now >= view.valid_until),
                MembershipUpdate::Unavailable { .. } => (false, false),
            };
            if now >= valid_until {
                *update = MembershipUpdate::Unavailable {
                    sequence: sequence + 1,
                    routing_generation: routing_generation + u64::from(was_confirmed),
                };
                return;
            }
            let changed = match update {
                MembershipUpdate::Confirmed(view) => eligible_ids(&view.membership) != eligible,
                MembershipUpdate::Unavailable { .. } => true,
            };
            // A coalesced update must carry both the withdrawal and reconfirmation.
            let increment = if expired { 2 } else { u64::from(changed) };
            *update = MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence: sequence + 1,
                routing_generation: routing_generation + increment,
                membership: membership.clone(),
                sample_started_at,
                valid_until,
            });
        });
        Ok(())
    }

    pub(super) fn withdraw_membership(&self) {
        self.membership_updates.send_if_modified(|update| {
            if let MembershipUpdate::Confirmed(view) = update {
                *update = MembershipUpdate::Unavailable {
                    sequence: view.sequence + 1,
                    routing_generation: view.routing_generation + 1,
                };
                true
            } else {
                false
            }
        });
    }
}

fn eligible_members(membership: &Membership) -> impl Iterator<Item = &Member> {
    membership
        .members
        .iter()
        .filter(|member| !member.draining && member.is_live(membership.now_ms))
}

fn eligible_ids(membership: &Membership) -> Vec<&str> {
    let mut ids: Vec<_> = eligible_members(membership)
        .map(|member| member.instance_id.as_str())
        .collect();
    ids.sort_unstable();
    ids
}

#[cfg(test)]
mod membership_tests {
    use super::super::activation::membership_test_support::SampleStore;
    use super::*;

    fn member(id: &str, expires_at_ms: i64) -> Member {
        Member {
            instance_id: id.into(),
            protocol: super::super::super::PROTOCOL_VERSION,
            relay_address: "fixture".into(),
            expires_at_ms,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 16,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn membership_counts_implicit_expiry_and_reconfirmation() {
        let local = member("a", 1000);
        let coordinator = OwnershipCoordinator::prepare(
            Arc::new(crate::agent_ownership::test_support::MemoryOwnershipStore::default()),
            local.clone(),
        );
        let updates = coordinator.subscribe_membership();
        assert_eq!(updates.borrow().counters(), (0, 0));
        let started = Instant::now();
        let lease_end = started + Duration::from_secs(1);
        let mut sample = Membership {
            now_ms: 0,
            members: vec![local, member("b", 30)],
        };
        coordinator
            .publish_membership(started, &sample, lease_end)
            .unwrap();
        let MembershipUpdate::Confirmed(first) = updates.borrow().clone() else {
            panic!("expected confirmed membership");
        };
        assert_eq!(first.valid_until, started + Duration::from_millis(30));
        assert_eq!((first.sequence, first.routing_generation), (1, 1));

        sample.members.reverse();
        sample.members[0].owned_agents = 3;
        coordinator
            .publish_membership(started, &sample, lease_end)
            .unwrap();
        assert_eq!(updates.borrow().counters(), (2, 1));

        tokio::time::advance(Duration::from_millis(30)).await;
        sample.now_ms = 30;
        coordinator
            .publish_membership(Instant::now(), &sample, lease_end)
            .unwrap();
        assert_eq!(updates.borrow().counters(), (3, 3));

        coordinator.stop_admission();
        assert!(matches!(
            *updates.borrow(),
            MembershipUpdate::Unavailable { .. }
        ));
        assert_eq!(updates.borrow().counters(), (4, 4));
    }

    #[tokio::test]
    async fn membership_refresh_requests_are_coalesced() {
        let coordinator = OwnershipCoordinator::prepare(
            Arc::new(crate::agent_ownership::test_support::MemoryOwnershipStore::default()),
            member("a", 1000),
        );
        coordinator.request_membership_refresh();
        coordinator.request_membership_refresh();
        coordinator.membership_refresh_requested().await;
        assert!(
            tokio::time::timeout(Duration::ZERO, coordinator.membership_refresh_requested())
                .await
                .is_err()
        );
    }

    fn sample(members: Vec<Member>) -> Membership {
        Membership { now_ms: 0, members }
    }

    #[tokio::test(start_paused = true)]
    async fn concurrent_short_grants_share_the_newly_confirmed_placement() {
        let local = member("local", 3600);
        let store = SampleStore::new(sample(vec![local.clone()]));
        let coordinator = OwnershipCoordinator::register_with_policy(
            store.clone(),
            local.clone(),
            false,
            MaintenancePolicy::ContainFailures,
        )
        .await
        .unwrap();
        tokio::time::advance(Duration::from_millis(1700)).await;
        let heartbeat = store.enqueue();
        let mut requests = Vec::new();
        for _ in 0..100 {
            let mut grant =
                Box::pin(coordinator.refresh_placement_for_grant(Duration::from_secs(2)));
            assert!(futures_util::poll!(&mut grant).is_pending());
            requests.push(grant);
        }
        // One redundant read would outlive every waiting receiver's lease.
        *store.next_view.lock().unwrap() =
            Some((Duration::from_millis(1500), sample(vec![local.clone()])));
        heartbeat.send(sample(vec![local])).unwrap();
        let leases = tokio::time::timeout(
            Duration::from_millis(layer3_adapter::owner_protocol::SANDBOX_RECEIVER_LEASE_MS),
            futures_util::future::try_join_all(requests),
        )
        .await
        .expect("all receivers should observe the completed heartbeat")
        .unwrap();
        assert_eq!(leases.len(), 100);
        assert!(leases
            .iter()
            .all(|view| view.sequence == leases[0].sequence));
        assert_eq!(store.started.available_permits(), 1);
        assert!(store.next_view.lock().unwrap().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn a_queued_grant_must_still_refresh_a_short_peer_view() {
        let local = member("local", 3600);
        let store = SampleStore::new(sample(vec![local.clone()]));
        let coordinator = OwnershipCoordinator::register_with_policy(
            store.clone(),
            local.clone(),
            false,
            MaintenancePolicy::ContainFailures,
        )
        .await
        .unwrap();
        tokio::time::advance(Duration::from_millis(1700)).await;
        let heartbeat = store.enqueue();
        let mut first = Box::pin(coordinator.refresh_placement_for_grant(Duration::from_secs(2)));
        let mut next = Box::pin(coordinator.refresh_placement_for_grant(Duration::from_secs(2)));
        assert!(futures_util::poll!(&mut first).is_pending());
        assert!(futures_util::poll!(&mut next).is_pending());
        heartbeat
            .send(sample(vec![local.clone(), member("peer", 1000)]))
            .unwrap();
        let original = first.await.unwrap();
        let refreshed = next.await.unwrap();
        assert!(refreshed.valid_until > original.valid_until);
        assert!(refreshed.sequence > original.sequence);
        assert_eq!(store.started.available_permits(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn grant_refresh_cannot_invalidate_a_contained_heartbeat() {
        let local = member("local", 3600);
        let store = SampleStore::new(sample(vec![local.clone()]));
        let coordinator = OwnershipCoordinator::register_with_policy(
            store.clone(),
            local.clone(),
            false,
            MaintenancePolicy::ContainFailures,
        )
        .await
        .unwrap();
        let original = *coordinator.member_deadline.lock().unwrap();
        let renewal = store.enqueue();
        let grant = store.enqueue();
        tokio::time::advance(Duration::from_millis(1700)).await;
        let mut step = Box::pin(coordinator.maintain_step());
        assert!(futures_util::poll!(&mut step).is_pending());
        store.started.acquire().await.unwrap().forget();

        // A placement request arrives between heartbeat dispatch and confirmation.
        tokio::time::advance(Duration::from_millis(20)).await;
        grant.send(sample(vec![local.clone()])).unwrap();
        let view = coordinator
            .refresh_placement_for_grant(Duration::from_secs(2))
            .await
            .unwrap();
        renewal.send(sample(vec![local.clone()])).unwrap();
        step.await.unwrap();
        assert!(coordinator.is_ready());
        assert_eq!(view.valid_until, original);
        assert_eq!(store.started.available_permits(), 0);

        // After the step settles, an otherwise idle writer can renew a short grant.
        tokio::time::advance(Duration::from_millis(1700)).await;
        let renewed = coordinator
            .refresh_placement_for_grant(Duration::from_secs(2))
            .await
            .unwrap();
        assert!(renewed.valid_until > original + Duration::from_millis(1700));
        assert_eq!(store.started.available_permits(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn grant_refresh_cannot_bypass_a_cancelled_heartbeat_episode() {
        let local = member("local", 3600);
        let store = SampleStore::new(sample(vec![local.clone()]));
        let coordinator = OwnershipCoordinator::register_with_policy(
            store.clone(),
            local.clone(),
            false,
            MaintenancePolicy::ContainFailures,
        )
        .await
        .unwrap();
        let original = *coordinator.member_deadline.lock().unwrap();
        let _held = store.enqueue();
        tokio::time::advance(Duration::from_millis(1700)).await;
        let mut step = Box::pin(coordinator.maintain_step());
        assert!(futures_util::poll!(&mut step).is_pending());
        drop(step);
        store.enqueue().send(sample(vec![local])).unwrap();
        let view = coordinator
            .refresh_placement_for_grant(Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(view.valid_until, original);
        assert_eq!(store.started.available_permits(), 1);
        assert_eq!(coordinator.skipped_heartbeats.load(Ordering::Acquire), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_late_placement_sample_withdraws_the_view_without_renewing_the_member() {
        let local = member("local", 3600);
        let store = SampleStore::new(sample(vec![local.clone()]));
        let coordinator = OwnershipCoordinator::register(store.clone(), local.clone())
            .await
            .unwrap();
        let updates = coordinator.subscribe_membership();
        let deadline = *coordinator.member_deadline.lock().unwrap();
        tokio::time::advance(Duration::from_millis(1800)).await;
        *store.next_view.lock().unwrap() = Some((
            Duration::from_millis(1100),
            Membership {
                now_ms: 2900,
                members: vec![local.clone()],
            },
        ));
        coordinator.refresh_membership_view().await.unwrap();
        assert!(matches!(
            *updates.borrow(),
            MembershipUpdate::Unavailable { .. }
        ));
        assert_eq!(*coordinator.member_deadline.lock().unwrap(), deadline);
        assert!(coordinator.is_ready());
        for members in [
            vec![],
            vec![member("local", 0)],
            vec![Member {
                draining: true,
                ..local.clone()
            }],
        ] {
            *store.next_view.lock().unwrap() = Some((Duration::ZERO, sample(members)));
            assert_eq!(
                coordinator.refresh_membership_view().await,
                Err(OwnershipError::Stale)
            );
        }
        tokio::time::sleep_until(deadline).await;
        assert!(!coordinator.is_ready());
    }

    #[tokio::test(start_paused = true)]
    async fn contradictory_live_membership_refuses_activation_and_withdraws_heartbeat() {
        let local = member("local", 10_000);
        let peer = member("peer", 10_000);
        let contradictory = sample(vec![
            local.clone(),
            peer.clone(),
            Member {
                draining: true,
                ..peer.clone()
            },
        ]);
        let invalid_store = SampleStore::new(contradictory.clone());
        let invalid = OwnershipCoordinator::prepare(invalid_store, local.clone());
        let updates = invalid.subscribe_membership();
        assert!(matches!(
            invalid.activate().await,
            Err(OwnershipError::Invalid(_))
        ));
        assert!(!invalid.is_registered());
        assert!(matches!(
            *updates.borrow(),
            MembershipUpdate::Unavailable { .. }
        ));

        let store = SampleStore::new(sample(vec![local.clone(), peer]));
        let coordinator = OwnershipCoordinator::register(store.clone(), local)
            .await
            .unwrap();
        let updates = coordinator.subscribe_membership();
        assert!(matches!(*updates.borrow(), MembershipUpdate::Confirmed(_)));
        store.enqueue().send(contradictory).unwrap();
        assert!(matches!(
            coordinator.maintain().await,
            Err(OwnershipError::Invalid(_))
        ));
        assert!(!coordinator.is_ready());
        assert_eq!(updates.borrow().counters(), (2, 2));
    }

    #[tokio::test(start_paused = true)]
    async fn overlapping_non_batch_heartbeats_cannot_publish_out_of_order() {
        let local = member("local", 10_000);
        let store = SampleStore::new(sample(vec![local.clone()]));
        let coordinator = OwnershipCoordinator::register(store.clone(), local.clone())
            .await
            .unwrap();
        let updates = coordinator.subscribe_membership();
        let old = store.enqueue();
        store
            .enqueue()
            .send(sample(vec![local.clone(), member("newer", 19_000)]))
            .unwrap();

        let first = tokio::spawn({
            let coordinator = coordinator.clone();
            async move { coordinator.maintain().await }
        });
        store.started.acquire().await.unwrap().forget();
        let mut second = Box::pin(coordinator.maintain());
        assert!(futures_util::poll!(&mut second).is_pending());
        assert_eq!(store.started.available_permits(), 0);

        old.send(sample(vec![local, member("older", 13_000)]))
            .unwrap();
        first.await.unwrap().unwrap();
        assert_eq!(updates.borrow().counters(), (2, 2));
        second.await.unwrap();
        let MembershipUpdate::Confirmed(current) = updates.borrow().clone() else {
            panic!("expected confirmed membership");
        };
        assert_eq!(eligible_ids(&current.membership), ["local", "newer"]);
        assert_eq!((current.sequence, current.routing_generation), (3, 3));
    }
}
