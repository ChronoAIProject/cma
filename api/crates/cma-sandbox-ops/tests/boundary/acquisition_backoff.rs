use std::time::Duration;

use cma_sandbox_ops::agent_worker::{
    acquisition_backoff::Backoff,
    acquisition_rules::{acquisition_cache_full, acquisition_delay_seconds, acquisition_waiting},
};
use layer2_core::sandbox::{store::PendingAgentWork, AgentStatus};
use layer2_core::AgentId;
use tokio::time::Instant;

#[test]
fn seed_only_delays_a_second_observation_of_the_same_work() {
    let id = AgentId("agent-observed".into());
    let first = pending();
    let cache = Backoff::default();
    let now = Instant::now();

    cache.stale(&id, first.clone(), false, now);
    assert!(cache.tracking(&id, now));
    assert!(!cache.waiting(&id, &first, now));
    assert!(cache.cooling(now).is_empty());

    cache.stale(&id, first.clone(), true, now);
    assert!(cache.waiting(&id, &first, now + Duration::from_millis(1_999)));
    assert!(!cache.waiting(&id, &first, now + Duration::from_secs(2)));
    let changed = PendingAgentWork {
        next_fence: first.next_fence + 1,
        ..first.clone()
    };
    assert!(!cache.waiting(&id, &changed, now));
    cache.stale(&id, changed.clone(), true, now);
    assert!(!cache.waiting(&id, &changed, now + Duration::from_secs(2)));
    assert!(!cache.tracking(&id, now + Duration::from_secs(120)));
    assert!(!cache.waiting(&id, &changed, now));

    cache.stale(&id, first, true, now);
    cache.clear(&id);
    assert!(!cache.tracking(&id, now));
    assert!(acquisition_waiting(true, true));
    assert!(!acquisition_waiting(false, true));
    assert!(!acquisition_waiting(true, false));
}

#[test]
fn caps_delay_and_evicts_the_oldest_observation() {
    assert_eq!(acquisition_delay_seconds(false, false, Some(20)), 0);
    assert_eq!(acquisition_delay_seconds(true, false, Some(0)), 2);
    assert_eq!(acquisition_delay_seconds(true, false, Some(2)), 4);
    assert_eq!(acquisition_delay_seconds(true, true, Some(4)), 4);
    assert_eq!(acquisition_delay_seconds(true, false, Some(16)), 30);
    assert_eq!(acquisition_delay_seconds(true, false, Some(u64::MAX)), 30);
    assert!(!acquisition_cache_full(1023));
    assert!(acquisition_cache_full(1024));

    let control_id = AgentId("agent-control".into());
    let control = PendingAgentWork {
        status: AgentStatus::Stopping,
        ..pending()
    };
    let control_cache = Backoff::default();
    let started = Instant::now();
    for _ in 0..3 {
        control_cache.stale(&control_id, control.clone(), true, started);
    }
    assert!(control_cache.waiting(
        &control_id,
        &control,
        started + Duration::from_millis(3_999)
    ));
    assert!(!control_cache.waiting(&control_id, &control, started + Duration::from_secs(4)));

    let cache = Backoff::default();
    let start = Instant::now();
    for index in 0..=1024 {
        cache.stale(
            &AgentId(format!("agent-{index}")),
            pending(),
            true,
            start + Duration::from_millis(index),
        );
    }
    let cooling = cache.cooling(start + Duration::from_millis(1024));
    assert_eq!(cooling.len(), 1024);
    assert!(!cooling.contains_key(&AgentId("agent-0".into())));
    assert_eq!(cooling[&AgentId("agent-1".into())], pending());
    assert_eq!(cooling[&AgentId("agent-1024".into())], pending());
}

fn pending() -> PendingAgentWork {
    PendingAgentWork {
        status: AgentStatus::Starting,
        operation: None,
        skill: None,
        first_message: None,
        ready_at: "2026-09-05T00:00:00Z".into(),
        attempts: 1,
        next_fence: 3,
        control_revision: None,
    }
}

#[test]
fn inspection_parking_binds_the_exact_owner_and_runtime() {
    use cma_sandbox_ops::agent_worker::inspection_park_rules::*;

    let owner = || InspectionOwner {
        agent: "agent",
        member: "holder",
        epoch: 5,
        protocol: 2,
    };
    assert!(matches_inspection_refusal(
        owner(),
        owner(),
        "runtime",
        Some("runtime")
    ));
    assert!(!matches_inspection_refusal(
        InspectionOwner {
            epoch: 4,
            ..owner()
        },
        owner(),
        "runtime",
        Some("runtime"),
    ));
    assert!(!matches_inspection_refusal(
        owner(),
        owner(),
        "foreign",
        Some("runtime")
    ));
    assert!(!matches_inspection_refusal(
        owner(),
        owner(),
        "runtime",
        None
    ));
    assert!(!permits_start_inspection_park(true, true));
    assert!(permits_start_inspection_park(true, false));
    assert!(permits_start_inspection_park(false, true));
}
