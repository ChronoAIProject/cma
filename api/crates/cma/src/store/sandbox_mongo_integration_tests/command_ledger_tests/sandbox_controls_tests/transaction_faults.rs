async fn failpoint_client() -> (Client, Client, String, String) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let name = format!("cma_sandbox_controls_{suffix}");
    let app = format!("cma-controls-{suffix}");
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    (admin, Client::with_options(options).unwrap(), name, app)
}
async fn disable(admin: &Client) -> i64 {
    let result = admin
        .database("admin")
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .unwrap();
    result
        .get_i64("count")
        .or_else(|_| result.get_i32("count").map(i64::from))
        .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn sandbox_controls_expiry_during_event_insert_rolls_back_all_effects() {
    let (admin, client, name, app) = failpoint_client().await;
    let (f, agents) = Fixture::retained(&client, &name).await;
    let record = f.admit("expire").await.unwrap();
    let proof = f.proof(&record, Duration::from_millis(500)).await;
    let before = f.documents().await;
    let configured = admin.database("admin").run_command(doc! { "configureFailPoint": "failCommand", "mode": { "times": 1_i32 }, "data": { "failCommands": ["insert"], "appName": &app, "blockConnection": true, "blockTimeMS": 1000_i32 } }).await.unwrap();
    let result = f.store.apply_sandbox_control(&record, proof).await;
    let entered = disable(&admin).await;
    assert!(
        entered
            > configured
                .get_i64("count")
                .or_else(|_| configured.get_i32("count").map(i64::from))
                .unwrap(),
        "the injected Mongo command must have executed"
    );
    assert_eq!(result, Err(SandboxControlError::Conflict));
    assert_eq!(f.documents().await, before);
    let reopened = retained::open(&admin, &name).await;
    assert_eq!(
        reopened.get_sandbox(&f.parent.id).await.unwrap().unwrap(),
        f.parent
    );
    assert_eq!(
        reopened
            .sandbox_control(&record.envelope.command_id)
            .await
            .unwrap(),
        Some(record)
    );
    for agent in agents {
        assert_eq!(
            reopened.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(&agent)
        );
        assert_eq!(
            reopened.agent_log(&agent.id, 0, 100).await.unwrap().len() as u64,
            agent.conversation.last_seq
        );
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn sandbox_controls_policy_revocation_during_transaction_cannot_commit() {
    let (admin, client, name, app) = failpoint_client().await;
    let f = Fixture::new(&client, &name).await;
    let record = f.admit("policy").await.unwrap();
    let proof = f.proof(&record, MAX_MEMBERSHIP_AGE).await;
    let replica = MongoSandboxStore::open(&admin, &name).await.unwrap();
    let configured = admin.database("admin").run_command(doc! { "configureFailPoint": "failCommand", "mode": { "times": 1_i32 }, "data": { "failCommands": ["update"], "appName": &app, "blockConnection": true, "blockTimeMS": 2000_i32 } }).await.unwrap();
    let count = configured
        .get_i64("count")
        .or_else(|_| configured.get_i32("count").map(i64::from))
        .unwrap();
    let store = f.store.clone();
    let work = record.clone();
    let pending = tokio::spawn(async move { store.apply_sandbox_control(&work, proof).await });
    let reached = admin.database("admin").run_command(doc! { "waitForFailPoint": "failCommand", "timesEntered": count + 1, "maxTimeMS": 5000_i32 }).await;
    let snapshot = replica
        .resource_access_snapshot(&record.envelope.target())
        .await
        .unwrap();
    let share = snapshot.shares[0].clone();
    let access =
        ResourceAccessService::new(Arc::new(replica), Arc::new(Membership(MAX_MEMBERSHIP_AGE)));
    let revoked = access
        .change_share(
            &context("owner"),
            Some("fixture"),
            ShareCommand {
                selector: share.selector,
                change: ShareChange::Revoke { share_id: share.id },
                expected_share_revision: Some(share.revision),
                idempotency_key: "revoke-held".into(),
            },
        )
        .await;
    let result = pending.await.unwrap();
    disable(&admin).await;
    reached.unwrap();
    revoked.unwrap();
    assert_eq!(result, Err(SandboxControlError::Conflict));
    assert_eq!(
        f.store.get_sandbox(&f.parent.id).await.unwrap(),
        Some(f.parent)
    );
    assert_eq!(
        f.store
            .sandbox_control(&record.envelope.command_id)
            .await
            .unwrap(),
        Some(record)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn sandbox_controls_ambiguous_commit_recovers_receipt_without_repeated_transition() {
    let (admin, client, name, app) = failpoint_client().await;
    let (f, agents) = Fixture::retained(&client, &name).await;
    let record = f.admit("ambiguous").await.unwrap();
    let proof = f.proof(&record, MAX_MEMBERSHIP_AGE).await;
    let configured = admin.database("admin").run_command(doc! { "configureFailPoint": "failCommand", "mode": { "times": 5_i32 }, "data": { "failCommands": ["commitTransaction"], "appName": &app, "writeConcernError": { "code": 50_i32, "codeName": "MaxTimeMSExpired", "errmsg": "injected ambiguous control commit" } } }).await.unwrap();
    let result = f.store.apply_sandbox_control(&record, proof).await;
    let entered = disable(&admin).await;
    assert!(
        entered
            > configured
                .get_i64("count")
                .or_else(|_| configured.get_i32("count").map(i64::from))
                .unwrap(),
        "the injected Mongo command must have executed"
    );
    assert_eq!(result, Err(SandboxControlError::Unavailable));
    crate::store::test_visibility::majority_barrier(&admin, &name).await;
    let reopened = retained::open(&admin, &name).await;
    let (service, worker) = retained::controls(&reopened);
    let actor = context("recipient");
    let id = &record.envelope.command_id;
    let stored = service.read(&actor, "fixture", id).await.unwrap();
    assert!(matches!(stored.status, SandboxControlStatus::Applied {
        disposition: SandboxControlDisposition::Scheduled, sandbox_revision, ..
    } if sandbox_revision == f.parent.revision + 1));
    let before = f.documents().await;
    assert_eq!((before.1.len(), before.2.len()), (1, 1));
    let retry = service
        .admit(
            &actor,
            "fixture",
            SandboxControlSubmission {
                sandbox_id: f.parent.id.clone(),
                command: SandboxControl::Pause,
                expected_revision: f.parent.revision,
                idempotency_key: "ambiguous".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(retry, stored);
    worker.run_one(id).await.unwrap();
    assert_eq!(service.read(&actor, "fixture", id).await.unwrap(), stored);
    let parent = reopened.get_sandbox(&f.parent.id).await.unwrap().unwrap();
    assert_eq!(parent.status, SandboxStatus::Pausing);
    assert_eq!(parent.revision, f.parent.revision + 1);
    let lease = parent.in_flight_operation().unwrap();
    crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::assert_parked_cohort(
        &reopened, &agents, lease,
    )
    .await;
    // The additive admission guard may advance; retained aggregate, command,
    // event and Agent history remain identical across retry.
    let after = f.documents().await;
    assert_eq!(before.1, after.1);
    assert_eq!(before.2, after.2);
    assert_eq!(before.3, after.3);
    let mut old = before.0;
    let mut new = after.0;
    old.remove("resource_share_guard");
    new.remove("resource_share_guard");
    assert_eq!(old, new);
    client.database(&name).drop().await.unwrap();
}
