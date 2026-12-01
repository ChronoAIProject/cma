use super::{
    adapter_test_server::HttpServer,
    delivery_tests::{command, stored},
    executor_tests::executor,
    scheduler::{Disposition, TargetExecutor},
    test_support::*,
    *,
};
use crate::{
    activity::{ActivityStore, Change, ConsumerState},
    delivery::{durable::receipt_for, intents::DeliveryOutcome},
    ingress::routing_store::test_server::{Row, Server},
};
use cmaeg_core::seal::seal_blob;
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn historical_recovery_does_not_reclaim_terminal_or_expired_uncertain_targets() {
    use std::sync::atomic::Ordering;

    for phase in [Phase::Prepared, Phase::Starting, Phase::Unknown] {
        let setup = Setup::new(supported()).await;
        let mut lease = setup.prepared().await;
        setup
            .journal()
            .transition(&mut lease, phase.clone())
            .await
            .unwrap();
        setup.journal().release(&mut lease).await.unwrap();
        setup
            .server
            .memory
            .clock
            .store(fixture::NOW + 900, Ordering::SeqCst);

        // Settle the proven pre-start expiry once, leaving the uncertain
        // starts untouched. Both records are still discoverable after restart.
        if phase == Phase::Prepared {
            assert!(matches!(
                setup.dispatch().await.unwrap(),
                DispatchOutcome::Terminal(Phase::Refused { .. })
            ));
        }
        let original = stored(&setup).await;
        let http = HttpServer::start().await;
        let recovered = setup
            .server
            .store()
            .recover_all_page(None, 32)
            .await
            .unwrap();
        assert!(recovered
            .plans
            .iter()
            .any(|plan| plan.identity == setup.plan.identity));
        for _ in 0..2 {
            let (runner, mut sends, work) = executor(&setup, &http);
            let runner = runner.with_legacy_recovery_pacing();
            assert!(matches!(runner.execute(&work).await, Disposition::Settled));
            assert!(sends.try_recv().is_err());
        }
        let retained = stored(&setup).await;
        assert_eq!(retained.phase, original.phase);
        assert_eq!(retained.ownership, original.ownership, "{phase:?}");
        assert!(http.seen().is_empty());
    }
}

#[tokio::test]
async fn historical_authority_denial_is_paced_and_accepted_response_remains_replayable() {
    use std::sync::atomic::Ordering;

    let setup = Setup::new(supported()).await;
    let DispatchOutcome::Replay {
        mut lease,
        response_id,
        ..
    } = setup.dispatch().await.unwrap()
    else {
        panic!("accepted response");
    };
    setup.journal().release(&mut lease).await.unwrap();
    setup
        .server
        .memory
        .clock
        .store(fixture::NOW + 900, Ordering::SeqCst);
    setup.current.revoke_at.store(0, Ordering::SeqCst);
    let original = stored(&setup).await;
    let http = HttpServer::start().await;
    let (runner, mut sends, work) = executor(&setup, &http);
    let runner = runner.with_legacy_recovery_pacing();
    let calls = setup.current.calls.load(Ordering::SeqCst);
    for _ in 0..2 {
        assert!(matches!(runner.execute(&work).await, Disposition::Settled));
    }
    assert_eq!(setup.current.calls.load(Ordering::SeqCst), calls + 1);
    assert_eq!(stored(&setup).await.ownership, original.ownership);
    assert!(http.seen().is_empty());
    assert!(sends.try_recv().is_err());

    setup.current.revoke_at.store(usize::MAX, Ordering::SeqCst);
    let DispatchOutcome::Replay {
        lease: mut recovered_lease,
        response_id: recovered,
        ..
    } = setup.dispatch().await.unwrap()
    else {
        panic!("accepted response remains available");
    };
    assert_eq!(recovered, response_id);
    setup.journal().release(&mut recovered_lease).await.unwrap();
    assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn expired_terminal_repairs_failed_activity_after_restart_and_queued_replay() {
    use std::sync::atomic::Ordering;
    let record = uuid::Uuid::new_v4().to_string();
    let request_for_record = || {
        fixture::request(
            |value| {
                fixture::targets(value);
                value["record_id"] = record.clone().into();
            },
            fixture::message("hello"),
        )
    };
    let request = request_for_record();
    let owner = request.channel.definition.owner.subject.clone();
    let mut setup = Setup::with_request(supported(), request_for_record()).await;
    let consumer_id = setup.target().launch.consumer.to_string();
    let activity_records = Server::start_realtime().await;
    activity_records.memory.channels.lock().unwrap().insert(
        record.clone(),
        Row {
            owner: owner.clone(),
            blob: seal_blob(
                &fixture::keys(),
                &serde_json::to_vec(&request.channel.definition.to_blob_json()).unwrap(),
            )
            .unwrap(),
            expiry: time::OffsetDateTime::now_utc().unix_timestamp() + 3600,
            version: 1,
        },
    );
    let activity = Arc::new(ActivityStore::new(
        activity_records.records.clone(),
        Arc::new(fixture::keys()),
    ));
    activity.received(&request).await.unwrap();
    activity
        .change(
            &record,
            request.activity.event_id.as_str(),
            &Change::state(&consumer_id, ConsumerState::Queued, None),
        )
        .await
        .unwrap();
    setup
        .server
        .memory
        .clock
        .store(fixture::NOW + 900, Ordering::SeqCst);
    // Simulate a crash after the durable refusal, before either reporting effect.
    assert!(matches!(
        setup.dispatch().await.unwrap(),
        DispatchOutcome::Terminal(Phase::Refused { .. })
    ));
    let before = activity.latest(&owner, &record).await.unwrap();
    assert_eq!(
        before.items[0]
            .consumers
            .iter()
            .find(|consumer| consumer.consumer_id == consumer_id)
            .unwrap()
            .state,
        ConsumerState::Queued
    );
    drop(activity);
    let restored = Arc::new(ActivityStore::new(
        activity_records.records.clone(),
        Arc::new(fixture::keys()),
    ));
    setup.dispatcher = Dispatcher::new(
        setup.server.store(),
        setup.journal().clone().with_activity(restored.clone()),
        setup.current.clone(),
        setup.port.clone(),
    );
    let http = HttpServer::start().await;
    let (runner, mut rx, work) = executor(&setup, &http);
    let runner = runner.with_legacy_recovery_pacing();
    let bucket_id = activity_records
        .memory
        .rows
        .lock()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    activity_records.fault(bucket_id, false, false);
    let ownership = stored(&setup).await.ownership;
    assert!(matches!(runner.execute(&work).await, Disposition::Settled));
    let before_retry = restored.latest(&owner, &record).await.unwrap();
    let consumer = before_retry.items[0]
        .consumers
        .iter()
        .find(|consumer| consumer.consumer_id == consumer_id)
        .unwrap();
    assert_eq!(consumer.state, ConsumerState::Queued);
    assert_eq!(stored(&setup).await.ownership, ownership);
    assert!(rx.try_recv().is_err());
    let (runner, mut rx, work) = executor(&setup, &http);
    let runner = runner.with_legacy_recovery_pacing();
    for _ in 0..2 {
        assert!(matches!(runner.execute(&work).await, Disposition::Settled));
        restored
            .change(
                &record,
                request.activity.event_id.as_str(),
                &Change::state(&consumer_id, ConsumerState::Queued, None),
            )
            .await
            .unwrap();
    }
    let after = restored.latest(&owner, &record).await.unwrap();
    let consumer = after.items[0]
        .consumers
        .iter()
        .find(|consumer| consumer.consumer_id == consumer_id)
        .unwrap();
    assert_eq!(consumer.state, ConsumerState::Failed);
    assert!(consumer.completed_at.is_some());
    assert!(
        matches!(stored(&setup).await.phase, Phase::Refused { code } if code == super::expiry::EXPIRED_BEFORE_START)
    );
    assert!(http.seen().is_empty());
    assert!(rx.try_recv().is_err());
    assert_eq!(setup.port.prepares.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn activity_terminal_outcome_survives_checkpoint_recovery_and_queued_replay() {
    for status in ["completed", "failed", "incomplete"] {
        for observe_live in [true, false] {
            let record = uuid::Uuid::new_v4().to_string();
            let request_for_record = || {
                fixture::request(
                    |value| {
                        fixture::targets(value);
                        value["record_id"] = record.clone().into();
                    },
                    fixture::message("hello"),
                )
            };
            let mut setup = Setup::with_request(supported(), request_for_record()).await;
            let request = request_for_record();
            let record = request.channel.definition.record_id.to_string();
            let owner = request.channel.definition.owner.subject.clone();
            let activity_records = Server::start_realtime().await;
            activity_records.memory.channels.lock().unwrap().insert(
                record.clone(),
                Row {
                    owner: owner.clone(),
                    blob: seal_blob(
                        &fixture::keys(),
                        &serde_json::to_vec(&request.channel.definition.to_blob_json()).unwrap(),
                    )
                    .unwrap(),
                    expiry: time::OffsetDateTime::now_utc().unix_timestamp() + 3600,
                    version: 1,
                },
            );
            let activity = Arc::new(ActivityStore::new(
                activity_records.records.clone(),
                Arc::new(fixture::keys()),
            ));
            activity.received(&request).await.unwrap();
            if observe_live {
                let journal = setup.journal().clone().with_activity(activity.clone());
                setup.dispatcher = Dispatcher::new(
                    setup.server.store(),
                    journal,
                    setup.current.clone(),
                    setup.port.clone(),
                );
            }
            let http = HttpServer::start().await;
            http.memory.lock().unwrap().config.replay_frames = Some(vec![
                json!({"type":"response.created","sequence_number":0,"response":{
                    "id":"resp_accepted","object":"response","status":"queued",
                    "conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
                json!({"type":format!("response.{status}"),"sequence_number":1,"response":{
                    "id":"resp_accepted","object":"response","status":status,
                    "conversation":{"id":"agt_native"},"metadata":{},"output":[],
                    "error":{"code":"provider_failed","message":"fixture failure"},
                    "incomplete_details":{"reason":"max_output_tokens"}}}),
            ]);
            let (runner, mut rx, work) = executor(&setup, &http);
            let (result, ()) = tokio::join!(runner.execute(&work), async {
                if status != "completed" {
                    command(&mut rx)
                        .await
                        .receipt
                        .send(receipt_for(DeliveryOutcome::Confirmed {
                            platform_message_id: Some("reply".into()),
                        }))
                        .unwrap();
                }
            });
            assert!(matches!(result, Disposition::Settled));
            assert!(matches!(
                stored(&setup).await.phase,
                Phase::Completed { .. }
            ));
            setup.server.change(&setup.target().id, |state| {
                state["phase"]["state"] = json!("accepted");
            });
            // Simulate a fresh process: no activity context cache, provider POST
            // or delivery is repeated after the acknowledged terminal cursor.
            let restored = Arc::new(ActivityStore::new(
                activity_records.records.clone(),
                Arc::new(fixture::keys()),
            ));
            let journal = setup.journal().clone().with_activity(restored.clone());
            setup.dispatcher = Dispatcher::new(
                setup.server.store(),
                journal,
                setup.current.clone(),
                setup.port.clone(),
            );
            let count = http.seen().len();
            let (resumed, mut rx, work) = executor(&setup, &http);
            assert!(matches!(resumed.execute(&work).await, Disposition::Settled));
            assert_eq!(http.seen().len(), count);
            assert!(rx.try_recv().is_err());
            restored
                .change(
                    &record,
                    request.activity.event_id.as_str(),
                    &Change::state("default", ConsumerState::Queued, None),
                )
                .await
                .unwrap();
            let page = restored.latest(&owner, &record).await.unwrap();
            let consumer = &page.items[0].consumers[0];
            let expected = if !observe_live {
                ConsumerState::Unknown
            } else if status == "completed" {
                ConsumerState::Completed
            } else {
                ConsumerState::Failed
            };
            assert_eq!(
                consumer.state, expected,
                "{status}, observed={observe_live}"
            );
            assert!(consumer.completed_at.is_some());
        }
    }
}
