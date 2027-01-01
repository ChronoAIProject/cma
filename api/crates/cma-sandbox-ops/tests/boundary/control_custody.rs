use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use cma_operation_runner::fenced_timeout::restart_agent_rules::CustodyLoss;
use cma_sandbox_domain::{lease::ActiveOpLease, status::AgentStatus};
use cma_sandbox_ops::agent_worker::control_custody::{
    confirmed_control_lease, track_control_lease, wait_for_control_custody_loss,
};
use layer2_core::{
    agent_ownership::{
        test_support::MemoryOwnershipStore, LifecycleResource, Member, OwnershipCoordinator,
        PROTOCOL_VERSION,
    },
    sandbox::store::SandboxStoreError,
    AgentId,
};

#[tokio::test(start_paused = true)]
async fn agent_control_watch_keeps_original_custody_and_expiry() {
    let agent = AgentId("agent-one".into());
    let original: ActiveOpLease = serde_json::from_value(serde_json::json!({
        "op_id": "restart:fixture",
        "op_kind": "restart_agent",
        "op_fence": 7,
        "owner_member": "owner-one",
        "lease_until_ms": 105,
        "deadline_at_ms": 200,
        "phase": "executing",
    }))
    .unwrap();
    assert!(
        track_control_lease(None, &agent, AgentStatus::Restarting, &original)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        confirmed_control_lease(None, &original),
        Ok(original.clone())
    );

    let coordinator = OwnershipCoordinator::register(
        Arc::new(MemoryOwnershipStore::default()),
        Member {
            instance_id: "owner-one".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 1,
        },
    )
    .await
    .unwrap();
    let mut renewed = original.clone();
    renewed.lease_until_ms = 110;
    let watch = track_control_lease(
        Some(&coordinator),
        &agent,
        AgentStatus::Restarting,
        &renewed,
    )
    .unwrap()
    .unwrap();
    let claim = watch.subscribe().borrow().clone().unwrap();
    assert_eq!(claim.resource, LifecycleResource::Agent);
    assert_eq!(claim.resource_id, "agent-one");
    assert_eq!(claim.status, "restarting");
    assert_eq!(
        confirmed_control_lease(Some(&watch), &original),
        Ok(renewed.clone())
    );

    let mut foreign = original.clone();
    foreign.owner_member = "owner-two".into();
    assert!(track_control_lease(
        Some(&coordinator),
        &agent,
        AgentStatus::Restarting,
        &foreign
    )
    .is_err());

    let mut mismatched = original.clone();
    mismatched.op_id = "restart:other".into();
    assert_eq!(
        confirmed_control_lease(Some(&watch), &mismatched),
        Err(SandboxStoreError::Conflict)
    );
    let mut after_renewal = renewed.clone();
    after_renewal.lease_until_ms += 1;
    assert_eq!(
        confirmed_control_lease(Some(&watch), &after_renewal),
        Err(SandboxStoreError::Conflict)
    );

    let started = tokio::time::Instant::now();
    let reads = AtomicUsize::new(0);
    let clock = || {
        reads.fetch_add(1, Ordering::Relaxed);
        100 + i64::try_from(started.elapsed().as_millis()).unwrap()
    };
    let lost = wait_for_control_custody_loss(Some(&watch), &original, &clock);
    let successor = renewed.reacquire_expired(renewed.lease_until_ms).unwrap();
    let withdraw = async {
        tokio::time::sleep(Duration::from_millis(3)).await;
        track_control_lease(
            Some(&coordinator),
            &agent,
            AgentStatus::Restarting,
            &successor,
        )
        .unwrap()
        .unwrap()
    };
    let (loss, _successor_watch) = tokio::join!(lost, withdraw);
    assert_eq!(loss, CustodyLoss::Withdrawn);
    assert_eq!(reads.load(Ordering::Relaxed), 1);
    assert_eq!(started.elapsed(), Duration::from_millis(3));
    assert_eq!(
        confirmed_control_lease(Some(&watch), &original),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        wait_for_control_custody_loss(Some(&watch), &original, &|| panic!(
            "a withdrawn watch does not sample the clock"
        ),)
        .await,
        CustodyLoss::Withdrawn
    );

    let started = tokio::time::Instant::now();
    let loss = wait_for_control_custody_loss(None, &original, &|| 100).await;
    assert_eq!(loss, CustodyLoss::Expired);
    assert_eq!(started.elapsed(), Duration::from_millis(5));
    let started = tokio::time::Instant::now();
    assert_eq!(
        wait_for_control_custody_loss(None, &original, &|| 105).await,
        CustodyLoss::Expired
    );
    assert_eq!(started.elapsed(), Duration::ZERO);
}
