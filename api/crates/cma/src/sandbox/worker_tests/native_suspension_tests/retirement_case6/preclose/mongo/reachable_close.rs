use super::{composed, *};
use crate::store::native_retirement_action::{is_receiver_close_failure, RetirementRecords};
use layer2_core::sandbox::store::AgentLogStore;
use layer2_core::sandbox::AgentLogKind;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn reachable_receiver_advances_persisted_close_without_releasing_quota() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("retirement_reachable_{}", Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let (fixture, mut sandbox, agents, _) = active_siblings().await;
    let mut agent = agents.into_iter().next().unwrap();
    composed::seed(
        &fixture,
        &store,
        &mut sandbox,
        &mut agent,
        SystemTime::now(),
    )
    .await;
    let receiver = Receiver::new(&fixture, &sandbox).await;
    receiver.recover_after.store(0, Ordering::SeqCst);
    let status_transport = fixture.backend.close_transport.lock().unwrap().take();
    assert!(status_transport.is_some());

    let parent = composed::parent_worker_with_probe(&fixture, store.clone(), "parent", None, true);
    let mut config = AgentWorkerConfig::new("child", "test");
    config.retry_delay = Duration::from_secs(90);
    let child = composed::configured_child_worker(&fixture, store.clone(), None, config);
    let read_agent = async || store.get_agent(&agent.id).await.unwrap().unwrap();
    let rows = client.database(&name).collection::<Document>("agents");
    let read_row = async || {
        rows.find_one(doc! { "_id": agent.id.as_str() })
            .read_concern(ReadConcern::majority())
            .await
            .unwrap()
            .unwrap()
    };
    let assert_charged = async || {
        let quota = store.owner_capacity(&sandbox.owner).await.unwrap();
        assert_eq!(quota.counts, vec![(SandboxStatus::Retiring, 1)]);
        assert_eq!(quota.retiring_released, 0);
    };

    composed::run_due(&parent, &sandbox.id).await;
    assert!(child.run_one(&agent.id, SystemTime::now()).await.unwrap());
    assert_eq!(read_agent().await.work.step, AgentWorkStep::CloseProcess);
    *fixture.backend.inspection_transport.lock().unwrap() = status_transport;
    assert!(child.run_one(&agent.id, SystemTime::now()).await.unwrap());
    *fixture.backend.inspection_transport.lock().unwrap() = None;

    let before = read_agent().await;
    assert_eq!(before.work.step, AgentWorkStep::CloseProcess);
    assert_eq!(before.work.attempts, 1);
    assert!(before.work.lease.is_none());
    let failure = store
        .agent_log_entry(&before.id, before.conversation.last_seq)
        .await
        .unwrap()
        .unwrap();
    assert!(is_receiver_close_failure(&before, &failure), "{failure:?}");
    assert_due_times(&read_row().await, &before.work.ready_at);
    assert!(!child.run_one(&agent.id, SystemTime::now()).await.unwrap());
    assert_charged().await;

    let challenges_before = receiver.calls.load(Ordering::SeqCst);
    // The retiring parent gives the ordinary close three opportunities before probing.
    for attempts in 2..=3 {
        composed::run_due(&parent, &sandbox.id).await;
        let pending = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
        assert_eq!(pending.work.attempts, attempts);
        assert_eq!(read_agent().await, before);
        assert_eq!(receiver.calls.load(Ordering::SeqCst), challenges_before);
    }
    composed::run_due(&parent, &sandbox.id).await;
    assert_eq!(receiver.calls.load(Ordering::SeqCst), challenges_before + 1);
    let after = read_agent().await;
    assert!(after.work.ready_at < before.work.ready_at);
    let mut expected = before.clone();
    expected.revision += 1;
    expected.work.ready_at = after.work.ready_at.clone();
    assert_eq!(after, expected);
    assert_due_times(&read_row().await, &after.work.ready_at);
    assert!(store.action(&sandbox.id).await.unwrap().is_none());
    assert!(!fixture
        .backend
        .calls
        .snapshot()
        .contains(&"retire-alternative".into()));
    assert_charged().await;

    assert!(rfc3339_at(SystemTime::now()) < before.work.ready_at);
    assert!(child.run_one(&agent.id, SystemTime::now()).await.unwrap());
    let closed = read_agent().await;
    assert_eq!(closed.work.step, AgentWorkStep::PublishStopped);
    let completed = store
        .agent_log_entry(&closed.id, closed.conversation.last_seq)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        completed.kind,
        AgentLogKind::WorkStepCompleted {
            step: AgentWorkStep::CloseProcess
        }
    ));
    assert!(rfc3339_at(SystemTime::now()) < before.work.ready_at);
    assert!(closed
        .work
        .receipts
        .iter()
        .any(|receipt| receipt.step == AgentWorkStep::CloseProcess));
    assert_charged().await;
    assert!(child.run_one(&agent.id, SystemTime::now()).await.unwrap());
    assert_eq!(read_agent().await.status, AgentStatus::Stopped);
    assert_charged().await;

    for _ in 0..8 {
        if store
            .get_sandbox(&sandbox.id)
            .await
            .unwrap()
            .unwrap()
            .status
            == SandboxStatus::Retired
        {
            break;
        }
        composed::run_due(&parent, &sandbox.id).await;
    }
    let retired = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(retired.runtime.is_none());
    assert!(retired.lifecycle.home.as_ref().unwrap().released);
    assert!(store
        .owner_capacity(&sandbox.owner)
        .await
        .unwrap()
        .counts
        .is_empty());
    receiver.server.abort();
    client.database(&name).drop().await.unwrap();
}

fn assert_due_times(row: &Document, expected: &str) {
    assert_eq!(row.get_str("work_ready_at").unwrap(), expected);
    let work = row
        .get_document("record")
        .unwrap()
        .get_document("work")
        .unwrap();
    assert_eq!(work.get_str("ready_at").unwrap(), expected);
}
