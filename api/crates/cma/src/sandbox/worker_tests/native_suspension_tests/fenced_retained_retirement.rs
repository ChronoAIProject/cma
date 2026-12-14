use super::*;
use crate::outbox::home::tests::settle_claimed_home;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::sandbox::worker::fenced_timeout::{Confirmed, PhaseBError};
use crate::sandbox::worker_tests::lifecycle_queue_tests::{
    b3_mongo_contracts::retained_worker, retained_provider_fixture::retained_fixture_scope,
};
use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, DebtPayload, WriteDisposition};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::AgentLogStore;
use layer2_core::sandbox::{AgentEffect, AgentLogKind, AgentWorkReceipt, SandboxCredentialSource};
use layer2_core::{sandbox_shard_id, OutboxStatus};
use mongodb::bson::{doc, Document};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn deleting_a_paused_native_sandbox_removes_its_crd_before_releasing_the_home() {
    verify_retirement_of_suspended_runtime(false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_after_lost_suspend_response_deletes_the_stopped_crd_and_settles_agents() {
    verify_retirement_of_suspended_runtime(true).await;
}

pub(super) async fn wait_for_suspend(native: &fixture::NativeFixture) {
    loop {
        if native.api.state.lock().unwrap().rows[api::MEMBER]["spec"]["operatingMode"]
            == "Suspended"
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn verify_retirement_of_suspended_runtime(lose_response: bool) {
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let store = Arc::new(store);
    let mut active = MongoSandboxStore::retained_pause_fixture_sandbox();
    let key_sha256 = "c".repeat(64);
    let credential = active.credential.current.as_mut().unwrap();
    credential.provider_key_id = format!("provided-{key_sha256}");
    credential.provider_state_version = 1;
    credential.expires_at.clear();
    active.credential.source = SandboxCredentialSource::Provided { key_sha256 };
    let native = fixture::NativeFixture::new(&mut active).await;
    native.transport.allow_suspend_detach();
    store.create_sandbox(active.clone()).await.unwrap();
    let now = SystemTime::now();
    let mut agent = lifecycle_queue_tests::ready_agent(&active, now);
    agent.conversation.runtime_generation = active.runtime.as_ref().unwrap().provision_generation;
    agent.work.receipts.push(AgentWorkReceipt {
        effect: AgentEffect::OpenConversation,
        operation_id: "fixture-original-agent".into(),
        request_sha256: "a".repeat(64),
        completed_at: rfc3339_at(now),
    });
    store
        .insert_retained_history_fixture(&mut agent, &rfc3339_at(now))
        .await;

    let pause = store.admit_updated_sandbox_pause_fixture(&active).await;
    let adapter = native.adapter.clone();
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    {
        let suspend = retained_fixture_scope(
            &store,
            &pause,
            "fixture-version",
            worker.execute_retained_pause(&store, &pause),
        );
        tokio::pin!(suspend);
        tokio::select! {
            result = tokio::time::timeout(Duration::from_secs(10), wait_for_suspend(&native)) => {
                result.expect("the original provider must observe the physical Suspend");
            }
            result = &mut suspend => panic!("Pause finished before provider Pod removal: {:?}", result.err()),
        }
        // The controller applies Suspend independently of the caller.
        assert!(native
            .api
            .state
            .lock()
            .unwrap()
            .rows
            .remove(api::POD)
            .is_some());
        if !lose_response {
            let receipt = tokio::time::timeout(Duration::from_secs(10), suspend)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                worker
                    .publish_admitted_pause(&store, &pause, receipt, &layer2_core::now_rfc3339())
                    .await
                    .unwrap(),
                Confirmed::Applied(()),
            );
        }
        // In the lost-response case this drops the first worker after the
        // external effect and before its aggregate publication.
    }
    let before = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(before.lifecycle.home, active.lifecycle.home);
    if lose_response {
        assert_eq!(before.status, SandboxStatus::Pausing);
        assert_eq!(before.runtime, active.runtime);
        assert!(before.lifecycle.suspended_runtime.is_none());
        assert!(store
            .read_pause_suspend_replay(&pause)
            .await
            .unwrap()
            .is_some());
    } else {
        assert_eq!(before.status, SandboxStatus::Paused);
        assert!(before.runtime.is_none());
        assert_eq!(before.retained_runtime_binding(), active.runtime.as_ref());
    }
    let predecessor_events = store.sandbox_events(&active.id, 0, 50).await.unwrap();
    let live = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert!(matches!(
        live.status,
        AgentStatus::Ready | AgentStatus::Paused
    ));
    assert_eq!(
        live.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(live.work.receipts, agent.work.receipts);
    let live_log = store.agent_log(&agent.id, 0, 50).await.unwrap();
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement(&RetireRequest {
            sandbox_id: &active.id,
            owner: &active.owner,
            op_id: "fixture-retire-suspended-runtime",
            member: "fixture-retirer",
            now_ms: store.outbox_debts().server_time_ms().await.unwrap(),
        })
        .await
        .unwrap()
    else {
        panic!("numbered retirement must preempt the original operation");
    };
    assert!(receipt.op_fence > pause.lease.op_fence);
    let retiring = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(retiring.status, SandboxStatus::Retiring);
    assert_eq!(
        retiring.in_flight_operation().unwrap().op_fence,
        receipt.op_fence
    );
    assert!(!retiring.lifecycle.home.as_ref().unwrap().released);
    let terminal = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(terminal.status, AgentStatus::Deleted);
    assert_eq!(terminal.operation_fence(), live.operation_fence() + 1);
    assert_eq!(
        terminal.conversation.conversation_id,
        live.conversation.conversation_id
    );
    assert_eq!(terminal.work.receipts, live.work.receipts);
    let agent_row = database
        .collection::<Document>("agents")
        .find_one(doc! { "_id": agent.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    let child_lease = agent_row.get_document("op_lease").unwrap();
    assert_eq!(child_lease.get_str("op_id").unwrap(), receipt.op_id);
    assert_eq!(
        child_lease.get_i64("op_fence").unwrap(),
        i64::try_from(terminal.operation_fence()).unwrap()
    );
    let log = store.agent_log(&agent.id, 0, 50).await.unwrap();
    assert_eq!(&log[..live_log.len()], live_log.as_slice());
    assert!(matches!(
        &log[live_log.len()..],
        [transition, deleted]
            if matches!(transition.kind, AgentLogKind::StatusChanged {
                from, to: AgentStatus::Deleted
            } if from == live.status)
            && matches!(deleted.kind, AgentLogKind::Deleted)
    ));
    let target = RetireTarget {
        sandbox_id: &receipt.sandbox_id,
        owner: &receipt.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let retention = Duration::from_secs(60);
    let now_ms = store.outbox_debts().server_time_ms().await.unwrap();
    assert_eq!(
        store
            .publish_retirement(&target, now_ms, retention)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    if lose_response {
        assert!(matches!(
            worker.execute_retained_pause(&store, &pause).await,
            Err(PhaseBError::CustodyLost)
        ));
        assert_eq!(
            store
                .publish_retained_pause(&pause, &"a".repeat(64), |_| panic!(
                    "stale Pause reached publication"
                ))
                .await
                .unwrap(),
            Confirmed::StaleFence,
        );
        let events = store.sandbox_events(&active.id, 0, 50).await.unwrap();
        assert_eq!(&events[..predecessor_events.len()], predecessor_events);
        assert!(!events.iter().any(|event| matches!(
            event.kind,
            SandboxEventKind::StatusChanged {
                to: SandboxStatus::Paused,
                ..
            }
        )));
    }

    let before_delete = {
        let mut state = native.api.state.lock().unwrap();
        assert_eq!(
            state.rows[api::MEMBER]["spec"]["operatingMode"],
            "Suspended"
        );
        assert!(state.rows.contains_key(api::VOLUME));
        let observer = store.clone();
        let id = active.id.clone();
        state.before_delete = Some(Box::new(move || {
            let observer = observer.clone();
            let id = id.clone();
            Box::pin(async move {
                let parent = observer.get_sandbox(&id).await.unwrap().unwrap();
                assert_eq!(parent.status, SandboxStatus::Retiring);
                assert!(!parent.lifecycle.home.as_ref().unwrap().released);
            })
        }));
        if lose_response {
            state.lose_member_delete = true;
        }
        state.calls.len()
    };
    let writer = store.outbox_debts();
    let shard = sandbox_shard_id(active.id.as_str());
    let due = writer.due_in(&[shard], now_ms, 8).await.unwrap();
    let [home] = due.as_slice() else {
        panic!("the original Home must be the only external debt")
    };
    let DebtPayload::Home(original) = &home.payload else {
        panic!("the stopped member must retain its exact Home authority")
    };
    assert_eq!(original.allocation_id, "warm-member");
    assert_eq!(original.allocation_uid, "member-uid");
    let release =
        retirement_case6::faults::RecordingRetirementProvider::home_release_for(adapter, home);
    let ClaimOutcome::Claimed(claim) = writer
        .claim_in(home, "fixture-home-worker", now_ms, now_ms + 60_000)
        .await
        .unwrap()
    else {
        panic!("original Home must be claimable")
    };
    let first = settle_claimed_home(&release, home, &claim, &|| true).await;
    let applied = if lose_response {
        let Err(crate::outbox::home::HomeReleaseFailure::Retry(error)) = first else {
            panic!("the lost provider delete must be retryable: {first:?}");
        };
        let failed_at = writer.server_time_ms().await.unwrap();
        let retry_at = failed_at + 1;
        assert_eq!(
            writer
                .finish_claim(
                    &claim,
                    AttemptResult::Retry {
                        next_attempt_at_ms: retry_at,
                        error,
                    },
                    failed_at
                )
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Pending)
        );
        assert_eq!(
            store
                .publish_retirement(&target, retry_at, retention)
                .await
                .unwrap(),
            RetirementPublication::Pending
        );
        let retry_at = crate::sandbox::worker_tests::wait_for_outbox_due(&writer, retry_at).await;
        let due = writer.due_in(&[shard], retry_at, 8).await.unwrap();
        let [retry] = due.as_slice() else {
            panic!("exact original Home must retry")
        };
        assert_eq!(retry.debt_key, home.debt_key);
        assert_eq!(retry.payload, home.payload);
        let ClaimOutcome::Claimed(replacement) = writer
            .claim_in(
                retry,
                "fixture-replacement-home-worker",
                retry_at,
                retry_at + 60_000,
            )
            .await
            .unwrap()
        else {
            panic!("the replacement must acquire the original Home debt")
        };
        let evidence = settle_claimed_home(&release, retry, &replacement, &|| true)
            .await
            .unwrap();
        writer
            .finish_claim(
                &replacement,
                evidence,
                writer.server_time_ms().await.unwrap(),
            )
            .await
            .unwrap()
    } else {
        writer
            .finish_claim(
                &claim,
                first.unwrap(),
                writer.server_time_ms().await.unwrap(),
            )
            .await
            .unwrap()
    };
    assert_eq!(applied, WriteDisposition::Applied(OutboxStatus::Settled));
    {
        let state = native.api.state.lock().unwrap();
        let deletes: Vec<_> = state.calls[before_delete..]
            .iter()
            .filter_map(|(method, path)| (method == "DELETE").then_some(path.as_str()))
            .collect();
        assert_eq!(deletes, [native.claim_path.as_str(), api::MEMBER]);
        for path in [api::MEMBER, api::POD, api::VOLUME] {
            assert!(!state.rows.contains_key(path));
        }
    }
    assert!(matches!(
        store
            .publish_retirement(&target, writer.server_time_ms().await.unwrap(), retention)
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    let retired = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert!(retired.runtime.is_none());
    assert!(retired.lifecycle.suspended_runtime.is_none());
    assert!(retired.lifecycle.home.as_ref().unwrap().released);
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(terminal));
    assert_eq!(store.agent_log(&agent.id, 0, 50).await.unwrap(), log);
    database.drop().await.unwrap();
}
