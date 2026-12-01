use super::*;
use layer2_core::sandbox::work_retry::{work_retry_policy, WorkRetryClass, WorkRetryFailure};
use std::time::{Duration, SystemTime};

fn stamp(seconds: u64) -> String {
    layer2_core::rfc3339_at(
        SystemTime::UNIX_EPOCH
            + Duration::from_secs(layer2_core::seconds_from_rfc3339(NOW).unwrap() + seconds),
    )
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_connection_retry_reopens_without_advancing_agent_or_log_custody() {
    use crate::store::agent_failure_pacing::{ConnectionRetryAdmission, ConnectionRetryRefusal};
    use layer2_core::sandbox::store::AgentConnectionRecoveryCandidate;

    let (client, name) = database("retained_connection_retry").await;
    let (peer_client, _) = database("retained_connection_retry_peer").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let peer = MongoSandboxStore::open(&peer_client, &name).await.unwrap();
    let agent = idle_connection_fixture(&store, "retained_retry", AgentStatus::Ready).await;
    let filter = doc! {"_id": agent.id.as_str()};
    let before = store
        .agents
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let history = store.agent_log(&agent.id, 0, 10).await.unwrap();
    let events = store
        .sandbox_events(&agent.sandbox_id, 0, 10)
        .await
        .unwrap();
    let persisted = peer.get_agent(&agent.id).await.unwrap().unwrap();
    let candidate = AgentConnectionRecoveryCandidate::from_agent(&persisted).unwrap();
    assert!(candidate.recovery_eligible);
    let seconds = layer2_core::seconds_from_rfc3339(NOW).unwrap();
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
    let base = Duration::from_secs(30);
    let class = ConnectionRetryRefusal::RuntimeUnavailable;
    let (left, right) = tokio::join!(
        store.admit_connection_retry(&candidate, at),
        peer.admit_connection_retry(&candidate, at)
    );
    let (ConnectionRetryAdmission::Due(left), ConnectionRetryAdmission::Due(right)) =
        (left.unwrap(), right.unwrap())
    else {
        panic!("both replicas should capture the same initial observation");
    };
    let (left_write, right_write) = tokio::join!(
        store.record_connection_retry(&left, class, at, base),
        peer.record_connection_retry(&right, class, at, base)
    );
    assert_ne!(left_write.unwrap(), right_write.unwrap());

    let reopened = MongoSandboxStore::open(&peer_client, &name).await.unwrap();
    assert!(matches!(
        reopened
            .admit_connection_retry(&candidate, at + base - Duration::from_secs(1))
            .await
            .unwrap(),
        ConnectionRetryAdmission::Held
    ));
    let retry_at = at + base;
    let ConnectionRetryAdmission::Due(retry) = reopened
        .admit_connection_retry(&candidate, retry_at)
        .await
        .unwrap()
    else {
        panic!("the stored retry should become due at its boundary");
    };
    assert!(reopened
        .record_connection_retry(&retry, class, retry_at, base)
        .await
        .unwrap());
    assert!(!store.clear_connection_retry(&retry).await.unwrap());
    let paced = reopened
        .agents
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let marker = paced.get_document("retained_connection_retry_v1").unwrap();
    assert_eq!(marker.get_i64("attempts").unwrap(), 2);
    assert_eq!(marker.get_i64("repeats").unwrap(), 1);
    assert_eq!(
        marker.get_str("ready_at").unwrap(),
        layer2_core::rfc3339_at(retry_at + base)
    );
    let until = retry_at + base * 2;
    assert_eq!(
        marker.get_str("until").unwrap(),
        layer2_core::rfc3339_at(until)
    );
    let ConnectionRetryAdmission::Due(current) = store
        .admit_connection_retry(&candidate, until)
        .await
        .unwrap()
    else {
        panic!("the exact backoff boundary should release the observation");
    };
    assert!(store.clear_connection_retry(&current).await.unwrap());
    assert_eq!(
        reopened.agents.find_one(filter).await.unwrap(),
        Some(before)
    );
    assert_eq!(reopened.agent_log(&agent.id, 0, 10).await.unwrap(), history);
    assert_eq!(
        reopened
            .sandbox_events(&agent.sandbox_id, 0, 10)
            .await
            .unwrap(),
        events
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retry_policy_mongo_agent_due_time_survives_reopen_and_lease_takeover() {
    let (client, name) = database("retry_policy_agent").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (_, _, mut current) = claimed_agent_work_fixture(&store, "retry_policy").await;
    // The existing fixture establishes the lineage and initial log evidence.
    current.requested_stop_reason = Some(layer2_core::sandbox::AgentStopReason::Owner);
    current.work.step = AgentWorkStep::CloseProcess;
    replace_agent_fixture(&store, &current).await;
    let mut seconds = 0;
    for attempt in 0..14 {
        let fence = current.work.lease.as_ref().unwrap().fence;
        let decision = work_retry_policy(
            WorkRetryClass::Maintenance,
            WorkRetryFailure::Transient,
            current.work.attempts,
            Duration::from_secs(30),
        );
        let due = seconds + decision.delay.as_secs();
        let mut next = current.clone();
        next.work.retry("worker", fence, stamp(due)).unwrap();
        next.revision += 1;
        next.updated_at = stamp(seconds);
        next.conversation.last_seq += 1;
        store
            .commit_agent_work(AgentWorkMutation {
                expected_agent_revision: current.revision,
                holder: "worker".into(),
                fence,
                agent: next.clone(),
                worktree: None,
                appended_at: stamp(seconds),
                sandbox_event: None,
                agent_logs: vec![AgentLogKind::WorkStepFailed {
                    step: current.work.step,
                    failure: TypedFailure {
                        class: "agent_runtime_unavailable".into(),
                        detail: "fixture".into(),
                    },
                }],
            })
            .await
            .unwrap();
        let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
        assert_eq!(reopened.get_agent(&current.id).await.unwrap(), Some(next));
        assert!(reopened
            .due_agent_work(&stamp(due - 1), 10)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            reopened.due_agent_work(&stamp(due), 10).await.unwrap(),
            vec![current.id.clone()]
        );
        current = reopened
            .claim_agent_work(&current.id, "worker", stamp(due), stamp(due + 60))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(current.work.attempts, attempt + 1);
        if attempt == 12 {
            let stale = current.clone();
            current = reopened
                .claim_agent_work(&current.id, "worker", stamp(due + 60), stamp(due + 120))
                .await
                .unwrap()
                .unwrap();
            assert!(
                current.work.lease.as_ref().unwrap().fence
                    > stale.work.lease.as_ref().unwrap().fence
            );
            assert_eq!(current.work.attempts, stale.work.attempts);
            seconds = due + 60;
        } else {
            seconds = due;
        }
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retry_policy_mongo_retirement_debt_remains_discoverable_at_its_due_time() {
    use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
    use crate::store::outbox_debts::{AttemptError, AttemptResult, ClaimOutcome, WriteDisposition};
    use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
    use layer2_core::{CompensationDebtKind, OutboxStatus};

    let (client, name) = database("retry_policy_sandbox").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut initial = sandbox("sbx_retry_policy");
    initial.credential.current = None;
    initial.credential.delivered = false;
    initial.lifecycle.home = Some(Box::new(native_home(&initial.id)));
    initial.lifecycle.runtime_generation_high_water = 1;
    store.create_sandbox(initial.clone()).await.unwrap();
    let hello = client
        .database("admin")
        .run_command(doc! {"hello": 1})
        .await
        .unwrap();
    let mongo_now = hello.get_datetime("localTime").unwrap().timestamp_millis();
    // Drive retries on a historical timeline while authorizing writes against
    // the real MongoDB clock.
    let mut now_ms = mongo_now - 86_400_000;
    let request = RetireRequest {
        sandbox_id: &initial.id,
        owner: &initial.owner,
        op_id: "fixture-retire-retry",
        member: "fixture-sealer",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("the original home must be sealed for retirement");
    };
    let sealed = store.get_sandbox(&initial.id).await.unwrap().unwrap();
    let shard = layer2_core::sandbox_shard_id(initial.id.as_str());
    let outbox = store.outbox_debts();
    for attempt in 0..5 {
        let candidates = outbox.due_in(&[shard], now_ms, 10).await.unwrap();
        let [current] = candidates.as_slice() else {
            panic!("the exact retirement debt must be due");
        };
        assert_eq!(current.kind, CompensationDebtKind::HomeStorageRelease);
        assert_eq!(current.origin_fence, Some(receipt.op_fence));
        assert_eq!(current.attempts, u64::from(attempt));
        let ClaimOutcome::Claimed(claim) = outbox
            .claim_in(current, "fixture-worker", now_ms, mongo_now + 120_000)
            .await
            .unwrap()
        else {
            panic!("the due retirement debt must be claimable");
        };
        let decision = work_retry_policy(
            WorkRetryClass::Maintenance,
            WorkRetryFailure::ExternalAction,
            attempt,
            Duration::from_secs(30),
        );
        let due_ms = now_ms + i64::try_from(decision.delay.as_millis()).unwrap();
        let retry = AttemptResult::Retry {
            next_attempt_at_ms: due_ms,
            error: AttemptError::Unavailable,
        };
        assert_eq!(
            outbox
                .finish_claim(&claim, retry.clone(), now_ms)
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Pending)
        );
        let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
        let peer = reopened.outbox_debts();
        assert_eq!(
            reopened.get_sandbox(&initial.id).await.unwrap(),
            Some(sealed.clone())
        );
        assert!(peer
            .due_in(&[shard], due_ms - 1, 10)
            .await
            .unwrap()
            .is_empty());
        let due = peer.due_in(&[shard], due_ms, 10).await.unwrap();
        let [next] = due.as_slice() else {
            panic!("the retained retry must be discoverable at its due time");
        };
        assert_eq!(next.debt_key, current.debt_key);
        assert_eq!(next.attempts, current.attempts + 1);
        assert_eq!(next.payload, current.payload);
        assert_eq!(
            peer.finish_claim(&claim, retry, now_ms).await.unwrap(),
            WriteDisposition::Superseded
        );
        assert_eq!(decision.parked, attempt >= 3);
        now_ms = due_ms;
    }
    client.database(&name).drop().await.unwrap();
}
