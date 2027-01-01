use super::*;
use crate::agent_ownership::coordination::{
    containment_test_support::{manager, Store},
    receiver_diagnostics::capture_acquisition_refusal,
};

#[tokio::test(start_paused = true)]
async fn the_first_failed_gate_names_the_refused_start() {
    let coordinator = manager(Arc::new(Store::default()), false, 1).await;
    let id = AgentId("agent".into());
    let refusal = || async {
        let start = async { coordinator.start_acquisition(&id, None).is_none() };
        let (refused, reason) = capture_acquisition_refusal(start).await;
        assert!(refused);
        reason
    };
    // Each step adds an earlier gate to the ones that already fail.
    coordinator.skipped_heartbeats.store(1, Ordering::SeqCst);
    assert_eq!(refusal().await, Some("heartbeat_skipped"));
    coordinator.dependency_hold.store(true, Ordering::SeqCst);
    assert_eq!(refusal().await, Some("dependency_hold"));
    coordinator.failed.send_replace(true);
    assert_eq!(refusal().await, Some("coordinator_failed"));
    coordinator.draining.store(true, Ordering::SeqCst);
    assert_eq!(refusal().await, Some("coordinator_draining"));
    *coordinator.member_deadline.lock().unwrap() = Instant::now();
    assert_eq!(refusal().await, Some("member_deadline"));
    assert!(coordinator.owned.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_contained_request_stops_at_its_earliest_gate() {
    let coordinator = manager(Arc::new(Store::default()), false, 1).await;
    let (id, other) = (AgentId("agent".into()), AgentId("other".into()));
    let ask = |id: AgentId| {
        let coordinator = coordinator.clone();
        capture_acquisition_refusal(async move {
            coordinator.acquire_contained(&id, None, false, None).await
        })
    };
    let refused = |answer: (Result<Option<Arc<Authority>>, OwnershipError>, _)| {
        assert!(matches!(answer.0, Ok(None)));
        answer.1
    };
    coordinator.skipped_heartbeats.store(1, Ordering::SeqCst);
    {
        let _admission = coordinator.acquisition.write().await;
        {
            let _turn = coordinator.agent_acquisitions.try_lock(&id).unwrap();
            let answer = ask(id.clone()).await;
            assert_eq!(refused(answer), Some("agent_acquisition_busy"));
        }
        let answer = ask(id.clone()).await;
        assert_eq!(refused(answer), Some("acquisition_admission_busy"));
    }
    let answer = ask(id.clone()).await;
    assert_eq!(refused(answer), Some("heartbeat_skipped"));
    coordinator.skipped_heartbeats.store(0, Ordering::SeqCst);

    let (held, reason) = ask(id.clone()).await;
    let held = held.unwrap().unwrap();
    assert!(held.is_current() && reason.is_none());
    let answer = ask(other.clone()).await;
    assert_eq!(refused(answer), Some("owner_capacity"));
    coordinator.dependency_hold.store(true, Ordering::SeqCst);
    let answer = ask(other).await;
    assert_eq!(refused(answer), Some("dependency_hold"));
    // The hold stops new owners only.
    let (again, _) = ask(id.clone()).await;
    assert!(Arc::ptr_eq(&again.unwrap().unwrap(), &held));

    coordinator.draining.store(true, Ordering::SeqCst);
    let (stale, reason) = ask(id).await;
    assert!(matches!(stale, Err(OwnershipError::Stale)));
    assert_eq!(reason, Some("coordinator_not_ready"));
}
