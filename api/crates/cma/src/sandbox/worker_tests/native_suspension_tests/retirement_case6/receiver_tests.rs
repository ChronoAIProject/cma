use super::*;

#[tokio::test]
async fn reachable_retirement_receiver_brings_only_its_failed_close_due() {
    use crate::store::native_retirement_action::{close_retry_is_due_later, RetirementRecords};
    use layer2_core::sandbox::{store::AgentLogStore, work_retry::WorkRetryFailure};

    for (recover_after_admission, provider_preflight_failure) in
        [(false, false), (true, false), (false, true)]
    {
        let (f, active, mut children, mut now) = active_siblings().await;
        children.sort_by(|left, right| left.id.cmp(&right.id));
        let receiver = Receiver::new(&f, &active).await;
        receiver
            .recover_after
            .store(usize::from(recover_after_admission), Ordering::SeqCst);
        let receiver_transport = f.backend.close_transport.lock().unwrap().take().unwrap();
        let clock = Arc::new(Mutex::new(now));
        let parent = parent_worker_with_unreachable_probe(&f, clock.clone());
        let child_worker = child_worker(&f, None, "backed-off-close");
        admit(&f, &active).await;

        now += Duration::from_secs(6);
        *clock.lock().unwrap() = now;
        assert!(parent.run_one(&active.id, now).await.unwrap());
        for agent in &children {
            assert!(child_worker.run_one(&agent.id, now).await.unwrap());
        }
        for _ in 0..2 {
            now += Duration::from_secs(6);
            *clock.lock().unwrap() = now;
            assert!(parent.run_one(&active.id, now).await.unwrap());
        }
        now += Duration::from_secs(6);
        *clock.lock().unwrap() = now;
        if provider_preflight_failure {
            f.backend
                .fail_retirement_status_preflight
                .store(true, Ordering::SeqCst);
        } else {
            *f.backend.inspection_transport.lock().unwrap() = Some(receiver_transport);
        }
        for agent in &children {
            assert!(child_worker.run_one(&agent.id, now).await.unwrap());
        }
        *f.backend.inspection_transport.lock().unwrap() = None;
        f.backend
            .fail_retirement_status_preflight
            .store(false, Ordering::SeqCst);
        let load =
            async |id: &layer2_core::AgentId| f.harness.store.get_agent(id).await.unwrap().unwrap();
        let before = load(&children[0].id).await;
        let sibling = load(&children[1].id).await;
        assert_eq!(before.work.step, AgentWorkStep::CloseProcess);
        assert_eq!(before.work.attempts, 1);
        let failed_close: layer2_core::sandbox::AgentLogEntry = f
            .harness
            .store
            .agent_log_entry(&before.id, before.conversation.last_seq)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            crate::store::native_retirement_action::is_receiver_close_failure(
                &before,
                &failed_close
            ),
            !provider_preflight_failure,
        );
        let at = rfc3339_at(now);
        let mut initial = before.clone();
        initial.work.attempts = 0;
        assert!(!close_retry_is_due_later(&active, &initial, &at));
        let mut held = before.clone();
        held.work.cleanup_not_before = Some(before.work.ready_at.clone());
        assert!(!close_retry_is_due_later(&active, &held, &at));
        let mut exhausted = before.clone();
        exhausted.work.attempts = WorkRetryFailure::Transient.retry_budget();
        assert!(!close_retry_is_due_later(&active, &exhausted, &at));
        let mut leased = before.clone();
        leased
            .work
            .claim(
                "other-child-worker".into(),
                &before.work.ready_at,
                rfc3339_at(now + Duration::from_secs(60)),
            )
            .unwrap();
        assert!(!close_retry_is_due_later(&active, &leased, &at));

        assert!(parent.run_one(&active.id, now).await.unwrap());
        let after = load(&before.id).await;
        let mut expected = before.clone();
        if !provider_preflight_failure {
            expected.revision += 1;
            expected.work.ready_at = rfc3339_at(now);
        }
        assert_eq!(after, expected);
        assert_eq!(load(&sibling.id).await, sibling);
        assert!(f
            .backend
            .retirement_records
            .action(&active.id)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            receiver.calls.load(Ordering::SeqCst),
            1 + usize::from(recover_after_admission)
        );
        assert_eq!(
            close_retry_is_due_later(&active, &after, &rfc3339_at(now)),
            provider_preflight_failure,
        );
        blocked(&f, &active, &children).await;

        assert_eq!(
            child_worker.run_one(&after.id, now).await.unwrap(),
            !provider_preflight_failure,
        );
        if !provider_preflight_failure {
            assert_eq!(
                load(&after.id).await.work.step,
                AgentWorkStep::PublishStopped
            );
        }
        assert_eq!(load(&sibling.id).await, sibling);
        receiver.server.abort();
    }
}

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
