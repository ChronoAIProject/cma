use cma_qualification::{
    warm_pool::{
        WarmPoolArmError, WarmPoolRegistry, WarmPoolResumeCause, DEFAULT_HOLD, MAX_HOLD,
        MAX_REACH_WINDOW,
    },
    ArmError, Registry,
};
use layer2_core::{
    agent_ownership::{
        test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, PROTOCOL_VERSION,
    },
    qualification::ControlContext,
    warm_pool::{WarmPoolHolder, WarmPoolPoint},
    AgentId,
};
use std::time::Duration;

#[tokio::test(start_paused = true)]
async fn control_checkpoint_boundaries() {
    let registry = Registry::default();
    let context = |n| ControlContext::from_digests([n; 32], [9; 32]);
    let limit = Duration::from_secs(30);
    let nanosecond = Duration::from_nanos(1);
    assert_eq!(
        registry.arm(context(0), Duration::ZERO).err(),
        Some(ArmError::InvalidLifetime)
    );
    assert_eq!(
        registry.arm(context(0), limit + nanosecond).err(),
        Some(ArmError::InvalidLifetime)
    );
    let arms: Vec<_> = (0..32)
        .map(|n| registry.arm(context(n), limit).unwrap())
        .collect();
    assert_eq!(
        registry.arm(context(0), limit).err(),
        Some(ArmError::AlreadyArmed)
    );
    assert_eq!(
        registry.arm(context(32), limit).err(),
        Some(ArmError::AtCapacity)
    );
    assert_eq!(
        registry.arm(context(0), Duration::ZERO).err(),
        Some(ArmError::InvalidLifetime)
    );

    let coordinator = OwnershipCoordinator::register(
        MemoryOwnershipStore::default().client(),
        Member {
            instance_id: "fixture".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://127.0.0.1:8080".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 2,
        },
    )
    .await
    .unwrap();
    let authority = coordinator
        .acquire(&AgentId("subject".into()))
        .await
        .unwrap()
        .unwrap();
    let owner = coordinator
        .capture_qualification_owner(&authority.token)
        .await
        .unwrap();
    let mut different = owner.agent_digest();
    different[31] ^= 1;
    let wrong = ControlContext::from_digests([1; 32], different);
    assert_eq!(
        registry.arm_with_owner(wrong, Duration::ZERO, owner).err(),
        Some(ArmError::WrongAgent)
    );
    tokio::time::advance(limit).await;
    let replacement = registry.arm(context(0), nanosecond).unwrap();
    drop(arms);
    assert_eq!(
        registry.arm(context(0), limit).err(),
        Some(ArmError::AlreadyArmed)
    );
    drop(replacement);
    assert!(registry.arm(context(0), limit).is_ok());
}

#[tokio::test(start_paused = true)]
async fn pool_checkpoint_boundaries() {
    let pool = WarmPoolRegistry::default();
    let point = WarmPoolPoint::ClaimAfterTxn1;
    let nanosecond = Duration::from_nanos(1);
    let reach = Duration::from_secs(960);
    let hold = Duration::from_secs(180);
    assert_eq!(MAX_REACH_WINDOW, reach);
    assert_eq!(MAX_HOLD, hold);
    assert_eq!(DEFAULT_HOLD, Duration::from_secs(30));
    for (window, duration) in [
        (Duration::ZERO, None),
        (reach + nanosecond, None),
        (reach, Some(Duration::ZERO)),
        (reach, Some(hold + nanosecond)),
    ] {
        assert_eq!(
            pool.arm(point, "", window, duration).err(),
            Some(WarmPoolArmError::InvalidLifetime)
        );
    }
    assert_eq!(
        pool.arm(point, "", reach, Some(hold)).err(),
        Some(WarmPoolArmError::EmptySelector)
    );
    let before = tokio::time::Instant::now();
    let first = pool.arm(point, "first", reach, Some(hold)).unwrap();
    assert_eq!(first.retire_at(), before + reach + hold);
    let second = pool.arm(point, "second", nanosecond, None).unwrap();
    assert_eq!(
        second.retire_at(),
        before + nanosecond + Duration::from_secs(30)
    );
    let remaining: Vec<_> = (2..32)
        .map(|n| pool.arm(point, &n.to_string(), reach, None).unwrap())
        .collect();
    assert_eq!(
        pool.arm(point, "first", reach, None).err(),
        Some(WarmPoolArmError::AlreadyArmed)
    );
    assert_eq!(
        pool.arm(point, "other", reach, None).err(),
        Some(WarmPoolArmError::AtCapacity)
    );
    tokio::time::advance(nanosecond).await;
    assert!(pool.arm(point, "other", reach, Some(nanosecond)).is_ok());
    drop((first, second, remaining));
}

#[cfg(unix)]
#[path = "boundary/transport.rs"]
mod transport;

#[path = "boundary/evidence.rs"]
mod evidence;

#[tokio::test(start_paused = true)]
async fn pool_alias_limit_and_release() {
    let registry = WarmPoolRegistry::default();
    let point = WarmPoolPoint::ClaimAfterTxn1;
    let window = Duration::from_secs(60);
    let arm = registry
        .arm(point, "root", window, Some(Duration::from_secs(10)))
        .unwrap();
    assert_eq!(registry.alias("other", &["unrelated"]), 0);
    assert_eq!(registry.alias("root", &["", "root", "a", "a"]), 1);
    let names: Vec<_> = (0..16).map(|i| format!("alias-{i}")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    assert_eq!(registry.alias("root", &names), 15);
    assert_eq!(registry.alias("root", &["overflow"]), 0);
    let holder = WarmPoolHolder {
        op_id: None,
        op_fence: None,
        claim_name: None,
        claim_uid: None,
        sandbox_id: None,
        pool_id: None,
    };
    assert_eq!(registry.reach(point, &["alias-15"], holder).await, None);
    let deadline = tokio::time::Instant::now() + window;
    let worker = tokio::spawn(async move { registry.reach(point, &["alias-14"], holder).await });
    let arrival = arm.reached(deadline).await.unwrap();
    assert_eq!(arrival.hold_ms, 10_000);
    assert_eq!(arrival.release_at_ms, arrival.reached_at_ms + 10_000);
    tokio::time::advance(Duration::from_millis(125)).await;
    assert!(arm.release());
    let resumed = arm.resumed(deadline).await.unwrap();
    assert_eq!(resumed.cause, WarmPoolResumeCause::Released);
    assert_eq!(resumed.cause.as_str(), "released");
    assert_eq!(resumed.held_ms, 125);
    assert_eq!(worker.await.unwrap(), Some(arm.id()));
    assert_eq!(WarmPoolResumeCause::HoldExpired.as_str(), "hold_expired");
    assert_eq!(WarmPoolResumeCause::ArmDropped.as_str(), "arm_dropped");
}
