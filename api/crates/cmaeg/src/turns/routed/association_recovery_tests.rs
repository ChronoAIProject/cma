use super::*;
use crate::{
    activity::{ActivityStore, Change, ConsumerState, ExecutionAttribution},
    ingress::routing_store::test_server::{Row, Server},
    turns::routed::{
        adapter_test_server::HttpServer,
        delivery_tests::{accepted, lane, stored},
        executor_tests::executor,
        projection_store_tests::delta,
        replay_batch::NoEffectBatch,
        test_support::*,
        Dispatcher, Phase,
    },
};
use futures_util::future::BoxFuture;
use std::sync::{atomic::Ordering, Mutex};

async fn fixture() -> (Setup, Server, Arc<ActivityStore>) {
    let request = fixture::request(
        |value| {
            fixture::targets(value);
            value["record_id"] = uuid::Uuid::new_v4().to_string().into();
            value["reply"]["auto_final"] = false.into();
        },
        fixture::message("association recovery"),
    );
    let setup = Setup::with_request(supported(), request.clone()).await;
    let records = Server::start_realtime().await;
    records.memory.channels.lock().unwrap().insert(
        setup.plan.identity.record_id.to_string(),
        Row {
            owner: setup.plan.identity.owner.clone(),
            blob: cmaeg_core::seal::seal_blob(
                &fixture::keys(),
                &serde_json::to_vec(&request.channel.definition.to_blob_json()).unwrap(),
            )
            .unwrap(),
            expiry: time::OffsetDateTime::now_utc().unix_timestamp() + 3600,
            version: 1,
        },
    );
    let activity = activity(&records);
    activity.received(&request).await.unwrap();
    (setup, records, activity)
}

fn activity(records: &Server) -> Arc<ActivityStore> {
    Arc::new(
        ActivityStore::new(records.records.clone(), Arc::new(fixture::keys()))
            .with_execution_attribution(true),
    )
}

async fn assert_public(setup: &Setup, activity: &ActivityStore, agent: Option<&str>) {
    let page = activity
        .latest(
            &setup.plan.identity.owner,
            setup.plan.identity.record_id.as_str(),
        )
        .await
        .unwrap();
    let public = crate::activity::public_page(&page);
    let consumer = public.items[0]
        .consumers
        .iter()
        .find(|consumer| consumer.consumer_id == setup.target().launch.consumer.as_str())
        .unwrap();
    assert_eq!(consumer.state, ConsumerState::Completed);
    assert_eq!(consumer.agent_id.as_deref(), agent);
}

struct BeforeCompleted {
    activity: Arc<ActivityStore>,
    owner: String,
    changes: Mutex<Vec<Change>>,
}
impl crate::turns::observer::ActivityObserver for BeforeCompleted {
    fn checkpoint<'a>(
        &'a self,
        record: &'a cmaeg_core::ids::RecordId,
        _event: &'a cmaeg_core::ids::EventId,
        change: Change,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if change.state == Some(ConsumerState::Completed) {
                let page = self
                    .activity
                    .latest(&self.owner, record.as_str())
                    .await
                    .unwrap();
                let consumer = page.items[0]
                    .consumers
                    .iter()
                    .find(|consumer| consumer.consumer_id == change.consumer)
                    .unwrap();
                assert_eq!(consumer.agent_id.as_deref(), Some("agt_native"));
            }
            self.changes.lock().unwrap().push(change);
        })
    }
}

#[tokio::test]
async fn buffered_terminal_publishes_association_before_completion_in_one_projection_commit() {
    let (mut setup, _records, activity) = fixture().await;
    let observer = Arc::new(BeforeCompleted {
        activity: activity.clone(),
        owner: setup.plan.identity.owner.clone(),
        changes: Mutex::new(Vec::new()),
    });
    setup.dispatcher = Dispatcher::new(
        setup.server.store(),
        setup
            .journal()
            .clone()
            .with_activity(activity.clone())
            .with_observer(observer.clone()),
        setup.current.clone(),
        setup.port.clone(),
    );
    let http = HttpServer::start().await;
    http.memory.lock().unwrap().config.replay_frames = Some(vec![serde_json::json!({
        "type":"response.completed", "sequence_number":0,
        "response":{"id":"resp_accepted", "object":"response", "status":"completed",
            "conversation":{"id":"agt_native"}, "metadata":{}, "output":[]}
    })]);
    let (runner, mut sends, work) = executor(&setup, &http);
    let dispatcher = runner.port.clone().dispatcher();
    let DispatchOutcome::Replay {
        mut lease,
        body,
        plan,
        ..
    } = dispatcher
        .dispatch(&work.identity, &work.target_id, "association-worker")
        .await
        .unwrap()
    else {
        panic!("accepted response")
    };
    let context = runner
        .delivery
        .capture_replay_plan(plan, &lease, *body)
        .await
        .unwrap();
    let version = lease.state.version;
    let clock = setup.server.memory.clock.clone();
    http.memory.lock().unwrap().config.on_snapshot = Some(Arc::new(move || {
        clock.fetch_add(21, Ordering::SeqCst);
    }));
    let mut released = false;
    let mut pending = None;
    assert!(matches!(
        runner
            .replay(
                &work,
                &dispatcher,
                &mut lease,
                &context,
                &mut released,
                &mut pending
            )
            .await
            .unwrap(),
        Disposition::Settled
    ));
    assert!(released);
    assert!(pending.is_none());
    // The due renewal lets the terminal prefix buffer before replay polls it.
    // One renewal and one projection/completion commit are the only target writes.
    assert_eq!(lease.state.version, version + 2);
    assert!(matches!(
        stored(&setup).await.phase,
        Phase::Completed { .. }
    ));
    assert_public(&setup, &activity, Some("agt_native")).await;
    assert_eq!(
        observer
            .changes
            .lock()
            .unwrap()
            .iter()
            .filter(|change| change.agent_id.as_deref() == Some("agt_native"))
            .count(),
        1
    );
    assert!(sends.try_recv().is_err());
}

async fn recover_completed(retained: bool) {
    for chunked in [false, true] {
        for attribution in [false, true] {
            let (mut setup, records, public) = fixture().await;
            let mut lease = accepted(&setup).await;
            let body = setup.journal().body(&lease).await.unwrap();
            let mut projection = ReplayProjection::new("resp_1".into());
            projection.native_agent_id = Some("agt_native".into());
            let mut batch = NoEffectBatch::new(&lease, &projection).unwrap().unwrap();
            let text = if chunked {
                "x".repeat(30_000)
            } else {
                "answer".into()
            };
            for frame in [delta(0, &text), recovery_frame("resp_1", 1, true)] {
                assert!(batch
                    .push(frame, &body, false, false, "failed")
                    .unwrap()
                    .is_none());
            }
            let (delivery, mut sends) = lane(&setup);
            let context = delivery
                .capture_replay(&setup.plan.identity, &setup.target().id, &lease, body)
                .await
                .unwrap();
            delivery
                .settle_no_effect_batch(&context, &mut lease, &batch)
                .await
                .unwrap();
            if attribution {
                let mut next = lease.state.clone();
                next.delivery.as_mut().unwrap().execution_attribution = ExecutionAttribution::new(
                    setup.target().launch.provider.slug.to_string(),
                    "resp_1".into(),
                    "association-executor".into(),
                );
                setup.journal().commit(&mut lease, next).await.unwrap();
            }
            setup
                .journal()
                .complete_for_executor(&mut lease, "resp_1")
                .await
                .unwrap();
            assert_eq!(
                lease.state.projection.as_ref().unwrap().is_inline(),
                !chunked
            );
            let mut completed = Change::state(
                setup.target().launch.consumer.as_str(),
                ConsumerState::Completed,
                Some("resp_1".into()),
            );
            completed.provider = Some(setup.target().launch.provider.slug.to_string());
            public
                .change(
                    setup.plan.identity.record_id.as_str(),
                    setup.plan.identity.event_id.as_str(),
                    &completed,
                )
                .await
                .unwrap();
            assert_public(&setup, &public, None).await;
            setup.server.memory.clock.store(
                if retained {
                    setup.target().launch.event.expires_at + 1
                } else {
                    lease.state.ownership.until + 1
                },
                Ordering::SeqCst,
            );
            setup
                .journal()
                .project_execution_state(
                    &setup.plan.identity,
                    setup.target().launch.consumer.as_str(),
                    &lease.state,
                )
                .await
                .unwrap();
            setup.dispatcher = Dispatcher::new(
                setup.server.store(),
                setup.journal().clone().with_activity(activity(&records)),
                setup.current.clone(),
                setup.port.clone(),
            );
            let recovery = RetainedRecovery::new();
            records.memory.unavailable_reads.store(1, Ordering::SeqCst);
            let dispatch = || {
                setup.dispatcher.dispatch_with_recovery(
                    &setup.plan.identity,
                    &setup.target().id,
                    "recover-association",
                    retained.then_some(&recovery),
                    None,
                )
            };
            assert!(matches!(dispatch().await, Err(ExecutionError::Unavailable)));
            assert_eq!(records.memory.unavailable_reads.load(Ordering::SeqCst), 0);
            assert_public(&setup, &public, None).await;
            assert!(matches!(
                dispatch().await.unwrap(),
                DispatchOutcome::Terminal(Phase::Completed { .. })
            ));
            assert_public(&setup, &public, Some("agt_native")).await;
            let page = public
                .latest(
                    &setup.plan.identity.owner,
                    setup.plan.identity.record_id.as_str(),
                )
                .await
                .unwrap();
            let projected = crate::activity::public_page(&page);
            let consumer = projected.items[0]
                .consumers
                .iter()
                .find(|consumer| consumer.consumer_id == setup.target().launch.consumer.as_str())
                .unwrap();
            assert_eq!(
                consumer.execution_reference.as_deref(),
                attribution.then_some("association-executor")
            );
            assert!(matches!(
                dispatch().await.unwrap(),
                DispatchOutcome::Terminal(Phase::Completed { .. })
            ));
            assert_public(&setup, &public, Some("agt_native")).await;
            assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
            assert!(sends.try_recv().is_err());
        }
    }
}

#[tokio::test]
async fn dispatcher_restores_completed_association_after_activity_outage() {
    recover_completed(false).await;
}

#[tokio::test]
async fn retained_recovery_restores_completed_association_after_activity_outage() {
    recover_completed(true).await;
}

#[tokio::test]
async fn accepted_association_recovers_without_a_delivery_checkpoint_or_live_lease() {
    let (setup, records, public) = fixture().await;
    let mut lease = accepted(&setup).await;
    let mut projection = ReplayProjection::new("resp_1".into());
    projection.native_agent_id = Some("agt_native".into());
    setup
        .journal()
        .save_projection(&mut lease, &projection)
        .await
        .unwrap();
    assert!(lease.state.delivery.is_none());
    public
        .change(
            setup.plan.identity.record_id.as_str(),
            setup.plan.identity.event_id.as_str(),
            &Change::state(
                setup.target().launch.consumer.as_str(),
                ConsumerState::Accepted,
                Some("resp_1".into()),
            ),
        )
        .await
        .unwrap();
    setup
        .server
        .memory
        .clock
        .store(lease.state.ownership.until + 1, Ordering::SeqCst);
    let writes = setup.server.memory.writes.load(Ordering::SeqCst);
    let journal = setup.journal().clone().with_activity(activity(&records));
    journal
        .project_execution_state(
            &setup.plan.identity,
            setup.target().launch.consumer.as_str(),
            &lease.state,
        )
        .await
        .unwrap();
    assert_eq!(setup.server.memory.writes.load(Ordering::SeqCst), writes);
    let page = public
        .latest(
            &setup.plan.identity.owner,
            setup.plan.identity.record_id.as_str(),
        )
        .await
        .unwrap();
    let consumer = page.items[0]
        .consumers
        .iter()
        .find(|consumer| consumer.consumer_id == setup.target().launch.consumer.as_str())
        .unwrap();
    assert_eq!(consumer.state, ConsumerState::Accepted);
    assert_eq!(consumer.agent_id.as_deref(), Some("agt_native"));
}
