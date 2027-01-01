use super::*;

pub(in crate::sandbox::worker_tests::native_suspension_tests::reopen_retirement_tests) async fn fenced_refused_reopen_then_retire(
    inactivity: bool,
) {
    use crate::sandbox::worker::fenced_timeout::Outcome;
    use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::retained_fixture_scope;
    use crate::store::MongoSandboxStore;
    use cma_core_store::agent_command_store::AgentCommandStore;
    use layer2_core::sandbox::agent_io::{AgentResponseStatus, CommandFailureCode};
    use layer2_core::sandbox::store::{SandboxEventStore, SandboxStore};
    use layer2_core::sandbox::{SandboxEventKind, SandboxReviveFailureClass};
    use layer3_adapter::wire::v4::RuntimeIdentity;

    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let store = Arc::new(
        store
            .enable_agent_ownership("fixture-retirement-local".into())
            .await
            .unwrap(),
    );
    let (native, reopening, ctx, agent) =
        fenced_reopen_with_provider(&database, &store, inactivity).await;
    let app = mongo_hierarchy(store.clone()).await;
    let command = store
        .reserve_retained_reopen_fixture_command(&reopening, &agent)
        .await;
    let owner = reopening.owner.as_str();
    let before = public_call(&app, &reopening.id, Method::GET, owner, StatusCode::OK).await;
    let runtime = RuntimeIdentity {
        sandbox_id: reopening.id.to_string(),
        generation: ctx.runtime_generation,
        home_identity: reopening
            .retained_home_recovery()
            .unwrap()
            .home_identity
            .clone(),
        boot_id: "b".repeat(32),
    };
    let adapter = Arc::new(ReopenReceiver {
        receiver: runtime,
        calls: AtomicUsize::new(0),
        provider: native.adapter.clone(),
    });
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let (worker, effects) =
        reopen_worker(&database, &store, &ctx.lease.owner_member, adapter.clone()).await;
    let admission_events = store.sandbox_events(&reopening.id, 0, 30).await.unwrap();
    let provider_version = native.api.state.lock().unwrap().rows[api::MEMBER]["metadata"]
        ["resourceVersion"]
        .as_str()
        .unwrap()
        .to_owned();
    let outcome = retained_fixture_scope(
        &store,
        &ctx,
        &provider_version,
        worker.execute_admitted(&store, &ctx, &effects),
    )
    .await
    .unwrap();
    assert_eq!(adapter.calls.load(Ordering::SeqCst), 1, "{outcome:?}");
    if matches!(outcome, Outcome::AwaitingQuiescence) {
        let shard = layer2_core::sandbox_shard_id(reopening.id.as_str());
        let fenced = store
            .read_admitted_sandbox_operation(&reopening.id, shard)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fenced.lease.op_id, ctx.lease.op_id);
        assert_eq!(fenced.lease.op_fence, ctx.lease.op_fence);
        assert_eq!(fenced.lease.phase, OpExecPhase::FencingRollback);
        assert!(matches!(
            retained_fixture_scope(
                &store,
                &fenced,
                "fixture-version",
                worker.execute_admitted(&store, &fenced, &effects),
            )
            .await
            .unwrap(),
            Outcome::RolledBack
        ));
    } else {
        assert!(matches!(outcome, Outcome::RolledBack));
    }
    let at = layer2_core::now_rfc3339();
    let paused = store.get_sandbox(&reopening.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert_eq!(paused.lifecycle.home, reopening.lifecycle.home);
    let settled = paused.operation_lease().unwrap();
    assert_eq!(settled.op_id, ctx.lease.op_id);
    assert_eq!(settled.op_fence, ctx.lease.op_fence);
    assert_eq!(settled.deadline_at_ms, ctx.lease.deadline_at_ms);
    assert_eq!(settled.originating_fence(), ctx.lease.originating_fence());
    assert!(paused.in_flight_operation().is_none());
    let events = store.sandbox_events(&reopening.id, 0, 31).await.unwrap();
    assert_eq!(
        &events[..admission_events.len()],
        admission_events.as_slice()
    );
    assert!(matches!(
        events.last().unwrap().kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Reviving,
            to: SandboxStatus::Paused,
        }
    ));
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
    let durable = store
        .get_command(&command.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(durable.receipt, command.receipt);
    assert_eq!(durable.status, AgentResponseStatus::Failed);
    assert_eq!(
        durable.work.failure.unwrap().code,
        CommandFailureCode::RuntimeUnavailable
    );

    // Historical workers published a terminal parent failure for this refusal.
    // Preserve replay of that exact parent and its original admission history.
    let (history_db, history) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let history = Arc::new(history);
    let mut failed = reopening.clone();
    let failure = SandboxReviveFailureClass::RestoreFailed
        .typed_failure("fixture retained conversation rejected");
    failed.lifecycle.paused_notice = None;
    failed.lifecycle.home_recovery = None;
    failed.work.settle(at.clone());
    failed
        .transition(SandboxStatus::Failed, at.clone(), Some(failure.clone()))
        .unwrap();
    failed.revision = 1;
    history.create_sandbox(failed.clone()).await.unwrap();
    let retained_lease = mongodb::bson::serialize_to_document(&ctx.lease).unwrap();
    let imported = history_db
        .collection::<mongodb::bson::Document>("sandboxes")
        .update_one(
            mongodb::bson::doc! { "_id": failed.id.as_str(), "op_lease": null },
            mongodb::bson::doc! { "$set": { "op_lease": retained_lease } },
        )
        .await
        .unwrap();
    assert_eq!(imported.modified_count, 1);
    for event in admission_events {
        history
            .append_sandbox_event(&failed.id, event.appended_at, event.kind)
            .await
            .unwrap();
    }
    history
        .append_sandbox_event(
            &failed.id,
            at.clone(),
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Reviving,
                to: SandboxStatus::Failed,
            },
        )
        .await
        .unwrap();
    history
        .append_sandbox_event(&failed.id, at, SandboxEventKind::Failed { failure })
        .await
        .unwrap();
    assert_eq!(
        history.get_sandbox(&failed.id).await.unwrap(),
        Some(failed.clone())
    );
    assert_eq!(failed.status, SandboxStatus::Failed);
    assert_eq!(failed.failure.as_ref().unwrap().class, "restore_failed");
    assert_eq!(failed.lifecycle.home, reopening.lifecycle.home);
    let historical_app = mongo_hierarchy(history).await;
    let body = public_call(
        &historical_app,
        &failed.id,
        Method::GET,
        owner,
        StatusCode::OK,
    )
    .await;
    public_call(
        &historical_app,
        &failed.id,
        Method::GET,
        "other",
        StatusCode::NOT_FOUND,
    )
    .await;
    assert!(body["lifecycle"].get("failed_operation").is_none());
    let result = &body["lifecycle"]["result"];
    assert_eq!(result["state"], "failed");
    assert_eq!(result["code"], "lifecycle_failed");
    assert_eq!(result["continuing"], false);
    assert_eq!(result["actions"], serde_json::json!(["observe", "retire"]));
    assert!(result.get("retry_after_seconds").is_none());
    for key in ["operation_id", "started_at", "result_due_at"] {
        assert_eq!(result[key], before["lifecycle"]["result"][key]);
    }
    let historical_replica = MongoSandboxStore::open(&client, history_db.name())
        .await
        .unwrap();
    let replica = mongo_hierarchy(Arc::new(historical_replica)).await;
    assert_eq!(
        public_call(&replica, &failed.id, Method::GET, owner, StatusCode::OK).await,
        body
    );
    history_db.drop().await.unwrap();
    let replica_store = Arc::new(
        MongoSandboxStore::open(&client, database.name())
            .await
            .unwrap(),
    );
    assert_eq!(
        replica_store.get_sandbox(&paused.id).await.unwrap(),
        Some(paused.clone())
    );
    let paused_view = public_call(&app, &paused.id, Method::GET, owner, StatusCode::OK).await;
    assert_eq!(paused_view["status"], "paused");
    assert!(paused_view["lifecycle"].get("operation").is_none());
    assert!(paused_view["lifecycle"].get("result").is_none());
    assert_eq!(paused_view["lifecycle"]["pause"]["reason"], "not_active");
    assert_eq!(paused_view["lifecycle"]["revive"]["allowed"], true);
    let replica = mongo_hierarchy(replica_store.clone()).await;
    assert_eq!(
        public_call(&replica, &paused.id, Method::GET, owner, StatusCode::OK).await,
        paused_view,
    );
    public_call(
        &replica,
        &paused.id,
        Method::GET,
        "other",
        StatusCode::NOT_FOUND,
    )
    .await;
    assert_eq!(agent.status, AgentStatus::Paused);

    public_call(
        &app,
        &failed.id,
        Method::DELETE,
        "other",
        StatusCode::NOT_FOUND,
    )
    .await;
    let receipt = tokio::time::timeout(
        Duration::from_secs(3),
        public_call(
            &app,
            &failed.id,
            Method::DELETE,
            owner,
            StatusCode::ACCEPTED,
        ),
    )
    .await
    .expect("owner DELETE must acknowledge retirement");
    assert_eq!(receipt["status"], "retiring");
    let retiring = replica_store
        .get_sandbox(&failed.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        retiring.in_flight_operation().unwrap().op_fence,
        ctx.lease.op_fence + 1
    );
    fenced_retirement_finality(&replica_store, &native, &paused, &retiring).await;
    let stopped = replica_store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(stopped.status, AgentStatus::Deleted);
    assert_eq!(
        stopped.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    database.drop().await.unwrap();
}
