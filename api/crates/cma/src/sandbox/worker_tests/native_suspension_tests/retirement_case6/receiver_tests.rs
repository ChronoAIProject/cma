use super::*;

#[tokio::test]
async fn alternating_ownership_challenges_keep_retirement_on_graceful_close() {
    use crate::store::native_retirement_action::RetirementRecords;

    let (f, active, children, mut now) = active_siblings().await;
    let receiver = Receiver::new(&f, &active).await;
    *f.backend.close_transport.lock().unwrap() = None;
    f.backend
        .fail_close_transiently
        .store(true, Ordering::SeqCst);
    let inventory = f.harness.adapter.runtime_inventory().await.unwrap();
    assert_eq!(inventory.len(), 1);
    assert!(inventory[0].lifecycle.is_running());
    let clock = Arc::new(Mutex::new(now));
    let parent = parent_worker_with_unreachable_probe(&f, clock.clone());
    let child = child_worker(&f, None, "intermittent-close");
    admit(&f, &active).await;

    for _ in 0..3 {
        now += Duration::from_secs(30);
        *clock.lock().unwrap() = now + Duration::from_secs(1);
        assert!(parent.run_one(&active.id, now).await.unwrap());
        for agent in &children {
            assert!(child.run_one(&agent.id, now).await.unwrap());
        }
    }
    blocked(&f, &active, &children).await;
    assert_eq!(receiver.calls.load(Ordering::SeqCst), 0);

    for calls_before in [0, 2] {
        // The admission challenge fails. The same receiver answers the dispatch
        // challenge, so deletion must stay fenced and the child can retry CloseProcess.
        receiver
            .recover_after
            .store(calls_before + 1, Ordering::SeqCst);
        now += Duration::from_secs(30);
        *clock.lock().unwrap() = now + Duration::from_secs(1);
        assert!(parent.run_one(&active.id, now).await.unwrap());
        assert_eq!(receiver.calls.load(Ordering::SeqCst), calls_before + 2);
        assert!(f
            .backend
            .retirement_records
            .action(&active.id)
            .await
            .unwrap()
            .is_none());
        for agent in &children {
            let before = f.harness.store.get_agent(&agent.id).await.unwrap().unwrap();
            assert!(before.work.attempts > 0);
            assert!(child.run_one(&agent.id, now).await.unwrap());
            let retry = f.harness.store.get_agent(&agent.id).await.unwrap().unwrap();
            assert_eq!(retry.work.step, AgentWorkStep::CloseProcess);
            assert_eq!(retry.work.attempts, before.work.attempts + 1);
        }
        blocked(&f, &active, &children).await;
        assert_eq!(
            f.harness.adapter.runtime_inventory().await.unwrap(),
            inventory
        );
    }

    f.backend
        .fail_close_transiently
        .store(false, Ordering::SeqCst);
    for _ in 0..2 {
        now += Duration::from_secs(30);
        for agent in &children {
            assert!(child.run_one(&agent.id, now).await.unwrap());
        }
    }
    for agent in &children {
        let stopped = f.harness.store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(stopped.status, AgentStatus::Stopped);
        assert!(stopped
            .work
            .receipts
            .iter()
            .any(|receipt| receipt.step == AgentWorkStep::CloseProcess));
    }
    assert_eq!(
        f.harness.adapter.runtime_inventory().await.unwrap(),
        inventory
    );

    for _ in 0..10 {
        now += Duration::from_secs(30);
        *clock.lock().unwrap() = now + Duration::from_secs(1);
        parent.run_one(&active.id, now).await.unwrap();
        if f.harness.stored(&active.id).await.status == SandboxStatus::Retired {
            break;
        }
    }
    let retired = f.harness.stored(&active.id).await;
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(retired.runtime.is_none());
    assert!(retired.lifecycle.home.unwrap().released);
    assert!(!f
        .backend
        .calls
        .snapshot()
        .contains(&"retire-alternative".into()));
    receiver.server.abort();
}

pub(super) async fn single_manager_admits_retirement_without_child_receiver_capture() {
    use crate::store::native_retirement_action::{RetirementPhase, RetirementRecords};

    let (f, active, _, mut now) = active_siblings().await;
    let receiver = Receiver::new(&f, &active).await;
    admit(&f, &active).await;
    let clock = Arc::new(Mutex::new(now));
    let worker = parent_worker_with_unreachable_probe(&f, clock.clone());
    f.backend.hold_finality.store(true, Ordering::SeqCst);
    let mut action = None;
    for _ in 0..10 {
        now += Duration::from_secs(6);
        *clock.lock().unwrap() = now + Duration::from_secs(1);
        worker.run_one(&active.id, now).await.unwrap();
        action = f
            .backend
            .retirement_records
            .action(&active.id)
            .await
            .unwrap();
        if action.is_some() {
            break;
        }
    }
    let action = action.expect("the parent admits a fresh receiver probe");
    assert_eq!(action.phase, RetirementPhase::Dispatching);
    assert!(action.observation.receiver.pod.is_uid_only());
    assert!(receiver.calls.load(Ordering::SeqCst) >= 2);
    assert_eq!(
        f.harness.stored(&active.id).await.status,
        SandboxStatus::Retiring
    );
    f.backend.hold_finality.store(false, Ordering::SeqCst);
    for _ in 0..10 {
        now += Duration::from_secs(6);
        *clock.lock().unwrap() = now + Duration::from_secs(1);
        worker.run_one(&active.id, now).await.unwrap();
        if f.harness.stored(&active.id).await.status == SandboxStatus::Retired {
            break;
        }
    }
    assert_eq!(
        f.harness.stored(&active.id).await.status,
        SandboxStatus::Retired
    );
    assert!(f
        .backend
        .retirement_records
        .action(&active.id)
        .await
        .unwrap()
        .is_none());
}
