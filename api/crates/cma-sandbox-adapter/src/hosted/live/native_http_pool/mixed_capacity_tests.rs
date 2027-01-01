use super::gate::{EphemeralAttempt, PhysicalSessionGate, PooledAllocation, PooledReuseAttempt};
use super::*;
use crate::agent_sandbox::native::{RuntimeCapacityAuthority, RuntimeCapacityConfig, RuntimePermitKind};
use std::sync::Arc;
use tokio::sync::Barrier;
use tokio::task::JoinSet;

#[tokio::test]
async fn a_hundred_native_users_share_one_physical_pool_and_leave_control_room() {
    let config = RuntimeCapacityConfig {
        stream_limit: 208,
        stream_reserve: 8,
        request_limit: 108,
        request_reserve: 8,
        native_http_session_limit: 108,
        native_http_session_reserve: 8,
        ..Default::default()
    };
    exercise_mixed_users(config).await;
}

async fn exercise_mixed_users(config: RuntimeCapacityConfig) {
    use RuntimePermitKind::{Request, Stream};
    use RuntimeWorkloadClass::{Continuity, Control, Ordinary};

    let capacity = RuntimeCapacityAuthority::new(config).unwrap();
    let gate = Arc::new(PhysicalSessionGate::new(config));
    let telemetry = telemetry::Pool::metrics(true, gate.limit, 8);
    let start = Arc::new(Barrier::new(100));
    let mut calls = JoinSet::new();
    for user in 0..100 {
        let capacity = capacity.clone();
        let gate = gate.clone();
        let start = start.clone();
        let telemetry = telemetry.clone();
        calls.spawn(async move {
            start.wait().await;
            let conversation = capacity.try_acquire(Stream, Ordinary).unwrap();
            let desktop = capacity.try_acquire(Stream, Ordinary).unwrap();
            let request = capacity.try_acquire(Request, Ordinary).unwrap();
            let slot = if user % 2 == 0 {
                let allocation = gate.try_admit_and_allocate_pooled(
                    Ordinary,
                    |physical, in_pool, checked_out| {
                        let name = format!("sandbox-{user}");
                        let binding = PodBinding {
                            sandbox_name: name.clone(),
                            sandbox_uid: name.clone(),
                            pod_name: name.clone(),
                            pod_uid: name.clone(),
                            pod_ip: std::net::Ipv4Addr::LOCALHOST.into(),
                            runtime_container_id: None,
                            runtime_restart_count: None,
                            runtime_generation: None,
                        };
                        NativeHttpSlot::new(
                            NativeHttpLane::Status,
                            NativeRuntimeIdentity {
                                epoch: 1,
                                sandbox_id: Some(name),
                                request_sha256: None,
                            },
                            binding,
                            telemetry,
                            (physical, in_pool, checked_out),
                        )
                    },
                    |_| {},
                );
                let PooledAllocation::Allocated(slot) = allocation else {
                    return None;
                };
                // Hold both the pool's and its caller's references, as a real checkout does.
                (Some((slot.clone(), slot)), None)
            } else {
                let EphemeralAttempt::Acquired(slot, _) = gate.try_acquire_ephemeral(Ordinary)
                else {
                    return None;
                };
                (None, Some(slot))
            };
            Some(((conversation, desktop), request, slot))
        });
    }
    let mut users = Vec::new();
    while let Some(result) = calls.join_next().await {
        if let Some(user) = result.unwrap() {
            users.push(user);
        }
    }
    assert_eq!(users.len(), 100, "all mixed native users hold their slots");
    assert_eq!(gate.allocated_count(), 100);
    assert!(capacity.try_acquire(Stream, Ordinary).is_err());
    assert!(capacity.try_acquire(Request, Ordinary).is_err());
    assert!(matches!(
        gate.try_acquire_ephemeral(Ordinary),
        EphemeralAttempt::Wait
    ));

    let mut protected = Vec::new();
    for _ in 0..8 {
        let stream = capacity.try_acquire(Stream, Continuity).unwrap();
        let request = capacity.try_acquire(Request, Control).unwrap();
        let EphemeralAttempt::Acquired(slot, _) = gate.try_acquire_ephemeral(Control) else {
            panic!("control lost its protected physical slot");
        };
        protected.push((stream, request, slot));
    }
    let pooled = users
        .iter()
        .find_map(|(_, _, (pooled, _))| pooled.as_ref())
        .unwrap();
    assert!(matches!(
        gate.try_admit_reused_pooled(&pooled.0, Ordinary),
        PooledReuseAttempt::ReserveRefused
    ));
    assert!(capacity.try_acquire(Stream, Continuity).is_err());
    assert!(capacity.try_acquire(Request, Control).is_err());
    assert!(matches!(
        gate.try_acquire_ephemeral(Control),
        EphemeralAttempt::Wait
    ));
    drop((users, protected));
    assert_eq!(gate.allocated_count(), 0);
    assert_eq!(capacity.available_streams(), config.stream_limit);
    assert_eq!(capacity.available_requests(), 108);
}
