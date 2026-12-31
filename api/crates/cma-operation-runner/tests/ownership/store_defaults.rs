use cma_operation_runner::agent_ownership::{
    HeartbeatError, Member, Membership, OwnershipError, OwnershipLease, OwnershipStore,
    OwnershipToken, PROTOCOL_VERSION,
};
use cma_sandbox_contract::owner_protocol::{
    OwnershipFailure, OwnershipFailureReason, OwnershipPhase,
};
use cma_sandbox_domain::placement::AgentPlacementTarget;
use cma_types::{AgentId, SandboxId};
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

/// A store with the required methods only. Its heartbeat answers after the given delay.
struct Plain {
    delay: Duration,
    heartbeat: Result<Membership, HeartbeatError>,
}

fn token(agent: &str, epoch: u64) -> OwnershipToken {
    OwnershipToken {
        agent_id: AgentId(agent.into()),
        instance_id: "manager".into(),
        epoch,
        protocol: PROTOCOL_VERSION,
    }
}

fn lease(token: OwnershipToken) -> OwnershipLease {
    OwnershipLease {
        token,
        expires_at_ms: 9,
    }
}

fn members() -> Membership {
    Membership {
        now_ms: 1,
        members: Vec::new(),
    }
}

fn plain() -> Plain {
    Plain {
        delay: Duration::ZERO,
        heartbeat: Ok(members()),
    }
}

#[async_trait::async_trait]
impl OwnershipStore for Plain {
    async fn register(&self, _: Member) -> Result<Membership, OwnershipError> {
        unreachable!("not a default")
    }

    async fn heartbeat(&self, _: &str, _: bool) -> Result<Membership, OwnershipError> {
        unreachable!("not a default")
    }

    async fn heartbeat_until(&self, _: &str, _: Instant) -> Result<Membership, HeartbeatError> {
        tokio::time::sleep(self.delay).await;
        self.heartbeat.clone()
    }

    async fn membership(&self) -> Result<Membership, OwnershipError> {
        Ok(members())
    }

    async fn owner(&self, _: &AgentId) -> Result<Option<OwnershipLease>, OwnershipError> {
        Ok(None)
    }

    async fn has_owner_history(&self, _: &AgentId) -> Result<bool, OwnershipError> {
        unreachable!("not a default")
    }

    async fn acquire(
        &self,
        agent: &AgentId,
        instance: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        assert_eq!(instance, "manager");
        Ok(Some(lease(token(agent.as_str(), 3))))
    }

    async fn renew(&self, token: &OwnershipToken) -> Result<OwnershipLease, OwnershipError> {
        if token.epoch == 0 {
            return Err(OwnershipError::Stale);
        }
        Ok(lease(token.clone()))
    }

    async fn release(&self, _: &OwnershipToken) -> Result<(), OwnershipError> {
        unreachable!("not a default")
    }

    async fn check(&self, _: &OwnershipToken) -> Result<(), OwnershipError> {
        unreachable!("not a default")
    }
}

#[tokio::test]
async fn a_store_without_a_proof_never_answers_for_it() {
    let store = plain();
    let agent = AgentId("agent".into());
    let token = token("agent", 7);
    let tokens = std::slice::from_ref(&token);
    let failure = OwnershipFailure {
        phase: OwnershipPhase::Challenge,
        reason: OwnershipFailureReason::LeaseMismatch,
        http_status: None,
        protocol: None,
        lease_ms: None,
    };
    let ends = [
        (
            "member_expiry_confirmed",
            store.member_expiry_confirmed("manager").await.err(),
        ),
        (
            "reconcile_acquisition",
            store.reconcile_acquisition(&agent, "manager").await.err(),
        ),
        (
            "observe_renewal_batch",
            store.observe_renewal_batch(tokens).await.err(),
        ),
        (
            "renew_lifecycle_leases",
            store.renew_lifecycle_leases("manager", &[]).await.err(),
        ),
        (
            "record_receiver_failure",
            store.record_receiver_failure(&token, failure).await.err(),
        ),
    ];
    for (call, end) in ends {
        assert!(
            matches!(end, Some(OwnershipError::Unavailable(_))),
            "{call}: {end:?}"
        );
    }
    let until = Instant::now() + Duration::from_secs(1);
    let batch = store.renew_batch(tokens).await.err();
    assert!(matches!(&batch, Some(OwnershipError::Invalid(_))));
    assert_eq!(store.renew_batch_until(tokens, until).await.err(), batch);
    let owners = store.reconciliation_owners(&[&agent]).await.unwrap();
    assert!(owners.is_empty());
    assert!(!store.receiver_diagnostics_enabled());
    assert!(!store.supports_batch_renewal());
    assert!(!store.supports_batch_observation());
    assert!(Arc::new(store).challenge_renewal(&token, until).is_none());
}

#[tokio::test]
async fn a_store_without_placement_acquires_by_the_agent() {
    let store = plain();
    let target = AgentPlacementTarget {
        agent_id: AgentId("agent".into()),
        sandbox_id: SandboxId("sandbox".into()),
    };
    assert_eq!(store.placement_target(&target.agent_id).await, Ok(None));
    assert!(store.parent_placement().is_none());
    let acquired = store.acquire_target(&target, "manager").await.unwrap();
    assert_eq!(acquired, Some(lease(token("agent", 3))));
    let owned = token("agent", 7);
    let renewed = store.renew_for_custody(&owned).await;
    assert_eq!(renewed, Ok(Some(lease(owned))));
    let refused = store.renew_for_custody(&token("agent", 0)).await;
    assert_eq!(refused, Err(OwnershipError::Stale));
}

#[tokio::test(start_paused = true)]
async fn a_heartbeat_ends_at_its_write_cutoff() {
    let second = Duration::from_secs(1);
    let begun = Instant::now();
    let late = Plain {
        delay: 3 * second,
        ..plain()
    };
    // The read cutoff does not extend the wait for a store that cannot separate it.
    let end = late
        .heartbeat_with_readback("manager", begun + second, begun + 9 * second)
        .await;
    assert_eq!(end, Err(HeartbeatError::Deadline));
    assert_eq!(Instant::now(), begun + second);

    let begun = Instant::now();
    let timely = Plain {
        delay: second,
        ..plain()
    };
    let end = timely
        .heartbeat_with_readback("manager", begun + 3 * second, begun)
        .await;
    assert_eq!(end, Ok((begun, members())));
    assert_eq!(Instant::now(), begun + second);

    let refused = Plain {
        heartbeat: Err(HeartbeatError::Store(OwnershipError::Stale)),
        ..plain()
    };
    let until = Instant::now() + second;
    let end = refused
        .heartbeat_with_readback("manager", until, until)
        .await;
    assert_eq!(end, Err(HeartbeatError::Store(OwnershipError::Stale)));
}
